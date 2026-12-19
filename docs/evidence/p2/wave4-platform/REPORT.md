# Wave 4 — 路线 P（平台）：Linux smoke 转绿 + 完整门禁、打包、Wayland、Xvfb E2E、Windows 静态修复

> 分支 `team/platform-parity4`（worktree `.worktrees/platform4`，基于 main `6b4c2c2`）。
> 口径：只有真的跑过并留下退出码的写「已验证」；Windows 一切结论都是静态的，**未在 Windows 实机验证**。
> 宿主：macOS（Apple M4，Darwin 27.2.0，rustc 1.100.0，FFmpeg 8.1）；Linux：colima VM（4 vCPU / 6 GiB，
> `COLIMA_HOME=/Volumes/DataExt/tmp/colima`）+ 容器 `editroom-linux`（Ubuntu 24.04.5 arm64，rustc 1.100.0，
> 外盘 `/Volumes/DataExt/tmp/editroom-linux/vm/{src,target}`，virtiofs）。
> 原始日志（不入库、外盘）：`/Volumes/DataExt/tmp/editroom-linux/logs/wave4-*`。

## 提交

| commit | 内容 |
| --- | --- |
| `bee98e7` | feat(scripts): Linux smoke 走 X server 抓图（`scripts/smoke.sh`、`scripts/lib/x11-capture.sh`、`scripts/linux-colima.sh`） |
| `c0afe82` | feat(scripts): E2E 脚本在 Linux 下把 `shot`/`compare-shot` 适配为根窗口抓图（`scripts/e2e-p2.sh`、`scripts/e2e-wave3.sh`、lib） |
| `800e424` | feat(scripts): `package-linux.sh` 打 LGPL ffmpeg CLI、校验产物；新增 `scripts/linux-wayland-capture.sh` |
| `dda9d33` | feat: Windows 静态修复（sysinfo 进程 CPU 时钟、`locate_ffmpeg`/`ffprobe_path`、HOME/USERPROFILE/APPDATA 路径、非 Unix 进程树结束、`package-windows.ps1`、API 快照 +1 行） |
| `38a3a87` | test: `paths_equal_is_case_sensitive_on_linux` 在大小写折叠卷（virtiofs）上打印原因跳过（大小写敏感卷断言不变） |
| `c1b35d7` | fix(scripts): `package-linux.sh` 的 Xvfb 窗口校验取 `import` 的退出码（之前取到被 kill 的 app 的 143）+ 打包证据 |
| `357fe20` | fix(scripts): Linux E2E 把 `key cmd-...` 发成 `ctrl-...`；app 提前退出时 watcher 记录 `skipped` 不再抓黑屏 + e2e-p2 证据 |
| `8be2c52` | docs: 本报告、`PLATFORM.md` 矩阵、Wayland 脚本 weston backend 名修正（`headless`）、e2e-wave3 证据 |
| `38853de` | docs: 本提交表补全（无代码改动） |
| `5bb4312` | merge: main `f694124` 合入（三个脚本冲突按「保留 main 先 cd 再 source、接回 Linux 块」解决；重生成 `PUBLIC-API.md`） |
| `801f39b` | fix(scripts): Linux E2E 在抓图 BLANK / skipped / missed 或 plan 不齐时失败（评审 P1-1、P2-6）；`x11_mean_abs_diff` 修 `\|\| true`/尺寸不同 255.000（P2-5）；lib 加窗口 id 辅助 |
| `276fbca` | fix(scripts): Linux smoke 按新窗口 id `import -window <id>` 抓应用窗口本身（评审 P2-4），头注「三次」（P2-5） |
| `e5d96fc` | fix(scripts): 打包脚本 GPL 守卫 fail-closed、缺 ffprobe 告警、verify 用正确的 ffprobe（评审 P2-2、P2-3） |
| `eaccdd4` | fix: `PATH` 只取绝对项（P2-1）、`taskkill` 走 `%SystemRoot%\System32\taskkill.exe`（P2-7） |
| `085a647` | docs: 报告/PLATFORM 措辞（P2-1、P2-7） |
| `faf8d16` | fix(scripts): `linux-colima.sh` 的 `FFMPEG_BIN` 改指 8.1.4 测试 CLI（见 §11） |
| 末次提交 | docs: 本评审修改记录、§11 重跑结果与 §10 磁盘 |

## 1. Linux `scripts/smoke.sh` 转绿

**根因**（Wave 3 已定位）：gpui 0.3.0 的 Linux 平台不实现 `Window::render_to_image`
（`gpui-0.3.0/src/platform.rs:1552`），`editroom-app --demo --capture <png>` 等 90 s 后退出 4；
窗口本身在 X11（含 Xvfb）下能打开并绘制。

**改动**
- 新增 `scripts/lib/x11-capture.sh`（smoke 与 E2E 共用）：`xwininfo` 等窗口、ImageMagick `import -window root`
  抓根窗口、ffmpeg `signalstats` 判非空白（`YMAX >= 32`，沿用 `linux-xvfb-capture.sh` 的口径与阈值），
  及一个 E2E 用的小节（见 §4）。日志只走 stderr，stdout 仍是调用方的。
- `scripts/smoke.sh`：macOS 分支逐字未变（`--demo --capture <png>`）；Linux 分支构建同一个
  `--features evidence` 二进制，后台跑 `editroom-app --demo`，等 `editroom-rs` 窗口出现后每 2 s 抓一次根窗口，
  **连续三次非空白且 md5 相同** 视为解码稳定（单对相同可能是两张加载中的帧），再判：
  退出码保持 macOS 语义 — `0` 非空白、`3` 空白、`4` 90 s 内一直变化（解码未完）、`5` 日志有
  `editroom-app: decode failed`、`1` 窗口没出现/没抓到、`2` 缺抓图工具。无 `DISPLAY` 时自己 `exec xvfb-run -a
  -s "-screen 0 1600x1000x24"` 重入（无头机器/CI/容器可直接跑；门禁里的 `xvfb-run -a scripts/smoke.sh` 不再二次包裹）。
- `scripts/linux-colima.sh`：新增 3d 步在容器里按需装 `imagemagick x11-utils`（apt 列表在基础镜像里被删了，
  所以 3c/3d 都补了 `apt-get update`）；summary 里多一行 `--- smoke verdict ---` 抄 `SMOKE ...` 行。

**容器内实测**（`xvfb-run -a scripts/smoke.sh`，容器 Ubuntu 24.04 arm64、Xvfb 1600×1000×24，无 GPU，llvmpipe）
- 手工一次（rsync 后、含 55.6 s 增量重建）：exit **0**，62 s；
  `SMOKE OK: window appeared after 1s, root grab settled after 6s and is non-blank (YMAX=235 YAVG=60.0876)`。
- 采样（每 1–2 s 抓一次，窗口出现后）：t=2 s 画面还在变（YAVG 30.37），t=3 s 起稳定
  （`md5 e6610144 YMAX=235 YAVG=62.2293`）直到 t=15 s —— 与 Wave 3 `linux-xvfb-capture.sh` 的 62.23 一致。
- 门禁 run2 里的 smoke：**exit 0**，10 s；
  `SMOKE OK: window appeared after 1s, root grab settled after 8s and is non-blank (YMAX=235 YAVG=60.0876)`。

## 2. colima 完整 8 门禁（HEAD `38a3a87`）

命令（分支 head，外盘 target，`-j 4`/`LINK_JOBS=1`）：

```bash
COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=4 LINK_JOBS=1 \
  LOG_FILE=docs/evidence/p2/wave4-platform/linux-colima.log scripts/linux-colima.sh
```

**run1**（HEAD `dda9d33`，`docs/evidence/p2/wave4-platform/linux-colima-run1-test101.log` +
`linux-colima-run1-console.log`，整轮 19m53s，含增量 build 409 s 与测试链接 660 s）：

| 门禁 | 退出码 | 耗时 | 说明 |
| --- | --- | --- | --- |
| cargo-fetch | 0 | 4s | |
| fmt | 0 | 4s | |
| build | 0 | 409s | `cargo build --workspace -j 1` |
| test | **101** | 660s | **1008 passed, 1 failed**：`editroom-mcp util::tests::paths_equal_is_case_sensitive_on_linux`（见下） |
| clippy | 0 | 13s | |
| clippy-evidence | 0 | 3s | |
| gen-media | 0 | 0s | |
| smoke | 0 | 95s | `SMOKE OK ... window appeared after 0s, settled after 8s, YMAX=235`（含 evidence 重编） |

**run1 的唯一红灯已修**（commit `38a3a87`）：测试的 scratch 目录跟随 `CARGO_TARGET_DIR`，本环境是 virtiofs →
宿主 APFS（大小写不敏感），`clip.mp4` 与 `Clip.MP4` 就是同一个文件（同 inode），`paths_equal` 返回 true 是**对的**；
该卷上没有「大小写敏感」可测（Wave 3 用 ext4 target 跑同一测试二进制为 1 passed）。现在测试先断言与卷属性无关的
部分（不存在的目标按名字大小写敏感比较），再探测 scratch 卷：大小写折叠卷打印
`SKIPPED: scratch folder ... is on a case-insensitive volume` 并断言两个拼写指向同一文件；大小写敏感卷上原断言照跑。

**run2（最终，HEAD `38a3a87`）**：`docs/evidence/p2/wave4-platform/linux-colima.log`（+ `linux-colima-run2-console.log`），
整轮 3m53s（依赖已缓存）：

| 门禁 | 退出码 | 耗时 | 说明 |
| --- | --- | --- | --- |
| cargo-fetch | 0 | 3s | |
| fmt | 0 | 3s | |
| build | 0 | 50s | 增量 |
| test | 0 | 159s | **1009 passed, 0 failed**（`totals: 1009 passed, 0 failed`） |
| clippy | 0 | 4s | `--workspace --all-targets -j 4 -- -D warnings` |
| clippy-evidence | 0 | 1s | `-p editroom-app --features evidence --all-targets` |
| gen-media | 0 | 0s | |
| smoke | 0 | 10s | `SMOKE OK: window appeared after 1s, root grab settled after 8s and is non-blank (YMAX=235 YAVG=60.0876)` |

裁决：`linux-colima: all 8 gates present exactly once and exit 0` → 脚本退出 **0**。
（`scripts/linux-colima.sh --selftest` 仍全 PASS。）

## 3. Linux 打包（`scripts/package-linux.sh`）与产物校验

**改动**
- `package-linux.sh` 新增：把与二进制链接的 FFmpeg 前缀（或 `FFMPEG_CLI_PREFIX`）下的 `bin/ffmpeg`、`bin/ffprobe`
  拷进 `usr/bin/`（`locate_ffmpeg()` 先找可执行文件旁边），若其 `ffmpeg -version` 的 configuration 行带
  `--enable-gpl`/`--enable-nonfree` 则**拒绝**捆绑（ARCHITECTURE.md §8）；CLI 额外链接的非系统库（libavfilter/
  libavdevice）也按 `ldd` 收进 `usr/lib`；
- 校验步骤（`SKIP_VERIFY=1` 可跳过）：① 带 AppDir `usr/lib` 的 `ldd` 对 `editroom-app` 与 `ffmpeg` 无
  `not found`；② `AppRun --new --import <clip> --append --export <mp4>` 无头导出产出视频流；③ 有
  `xvfb-run`+`xwininfo`+`import`+ffmpeg CLI 时，打包后的窗口在 Xvfb 下开窗并抓根窗口判非空白（`lib/x11-capture.sh`）。

**容器内实测**（HEAD `38a3a87`，`FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli`；日志 `package-linux.log`、`package-inspect.log`，
窗口图 `linux-package-window.jpg`，均在本目录）
- 先建**可再分发的 LGPL CLI**：从容器里已按固定 SHA-256 校验过的 `ffmpeg-8.1.4.tar.xz` 编到 `/opt/ffmpeg-cli`，
  configure：`--disable-gpl --disable-nonfree --disable-version3 --disable-static --enable-shared --disable-doc
  ... --enable-ffmpeg --enable-ffprobe --enable-libopenh264`（2m53s）→ `ffmpeg -encoders` 有 `libopenh264`、
  无 x264/x265；`ldd libavcodec` 仅多出 `libopenh264.so.7 => /lib/aarch64-linux-gnu/libopenh264.so.7`。
- `scripts/package-linux.sh`：首次（含 `cargo build --release -p editroom-app -j 4` 从零编 460 个 crate）
  **15m05s**（release 构建）后校验失败一次——是本脚本自己的 bug：Xvfb 窗口检查取了内层 `wait "$app"` 被 kill 后的
  143，而 `import` 已抓到非空白图（YMAX=224）→ 已修（`c1b35d7`：内层以 `import` 的退出码退出）。
  重跑（release 缓存命中）**rc 0，35 s**：
  - 产物：`vm/target/dist/Editroom-0.1.0-linux-aarch64.tar.gz`，**74,565,945 字节**，sha256
    `a50eeb0a57ec994cf530b7ff5f7e1dfb78c1ce79b2779748cfda3fe0e1d24d75`；
    AppDir `Editroom-0.1.0-aarch64.AppDir` 327M（`editroom-app` 303 MB 含完整 debuginfo；`usr/bin/ffmpeg` 461 KB、
    `ffprobe` 264 KB；`usr/lib` 7 个 FFmpeg 共享库；`AppRun`、`editroom-app.desktop`、占位 `editroom-app.png`）。
  - `verify: ldd editroom-app -> no missing libraries`；`verify: ldd ffmpeg -> no missing libraries`；
    `ldd usr/lib/*.so* | grep -ci -E 'x264|x265'` = **0**。
  - `verify: AppRun headless export exit 0`：`exported .../verify/out.mp4 (StreamCopy strategy, 0.04s)` → ffprobe：
    `h264 320x180, 2.0 s, 65,197 字节`（注意：这条是**流拷贝 remux**，没走编码器；补测打包内 CLI 直接编码
    `-c:v libopenh264` → exit 0，126,631 字节 h264 320x180）。
  - `verify: packaged window opened and painted under Xvfb (X root grab YMAX=224)`（1600×1000 根窗口抓图 →
    `linux-package-window.jpg`；`gui.log` 只有两条 `libEGL warning: DRI3 ...`）。
- **AppImage 未产出**：容器里没有 `appimagetool`，脚本按设计打印获取/运行命令并只给 AppDir + tar.gz；
  没有从网络下载未固定的 appimagetool 二进制。
- **限制/风险（如实）**：打包的 LGPL CLI 依赖宿主系统的 `libopenh264.so.7`（在 `/lib/aarch64-linux-gnu/`，
  按「系统前缀不打包」规则未收进 AppDir）→ 干净机器上还需要它（或把 OpenH264 静态/动态并包，涉及 OpenH264
  的许可与专利口径，留给 Leader/Owner 决定）；release 二进制带完整 debuginfo（303 MB，tar.gz 71 MB）；图标是占位图；
  AppImage 运行期需要 FUSE（未验证）。

## 4. Xvfb 下 E2E（`scripts/e2e-p2.sh`、`scripts/e2e-wave3.sh`）

**改动**（`scripts/e2e-*.sh` + `scripts/lib/x11-capture.sh`，commit `c0afe82`/`357fe20`）
- 脚本驱动的 `shot`/`compare-shot` 调 `Window::render_to_image`，Linux 上第一个 `shot` 就失败并中止脚本。
  Linux 分支改为跑**翻译过的脚本副本**：`shot <name>` → `wait 2500`（驱动在打印上一步 `ok` 后马上 `draw_frame`，
  后台 watcher 见上一步 `ok` 后等 1.25 s 用 `import -window root` 抓进 `<capture-dir>/<name>.png`）；`compare-shot`
  → 同样的 `wait`，watcher 抓到 `<work>/compare-<step>-<name>.png`，app 退出后用 ImageMagick MAE 与早先的 shot 比
  （0..255 平均绝对差，等价于驱动的 `mean_abs_diff`）；`key cmd-...` → `key ctrl-...`（见下）；其余行原样保留，
  所以步号与驱动的 `script [NN] ok:` 对齐。无 `DISPLAY` 时脚本自己 `exec xvfb-run -a -s "-screen 0 1600x1000x24"`。
  macOS 路径不变（原脚本原样运行）。
- **Linux 发现（app 侧，非本路文件）**：`key cmd-k` 在 Linux 上什么也不做 —— gpui 把 `cmd`/`super`/`win` 解析成
  `Modifiers::platform`（所有 OS），而 `command_for_keystroke`（`crates/editroom-app/src/content.rs:2192`）在非 macOS
  把快捷键表里的 `cmd-...` 映射成 `control`（真实 X11 按键带的是 control）；脚本驱动 `script_key` 把解析后的按键
  原样交给 `handle_key_core` → 不匹配。e2e-p2 第一次跑就停在第 19 步 `assert clip_count=4: actual 3`。
  本次在脚本翻译里把 `cmd` 改成 `ctrl`（Linux 用户按的本来就是 Ctrl）；**建议** U 路在 `script_key` 里把
  platform 修饰键按非 macOS 映射成 control，这样脚本不用改。

**e2e-p2.sh — 通过**（容器内 `xvfb-run`，HEAD 含 `357fe20`，`E2E_OUT_DIR` 外盘；证据 `e2e-p2/`）
- rc **0**，300 s：`e2e-p2 OK: 89 script steps, export 1660346 bytes, 8 screenshots`。
- X 根抓图 9 次（8 shot + 1 compare-shot 的当前帧）全部 `YMAX=235 nonblank`（`e2e-p2/shots-watch.log`）；
  `compare-shot 03_before_grade: mean abs diff 1.776 (min 0.2)`；导出 `1080x1920` 竖屏、`-14.0 LUFS`（目标 -14）；
  in/out range 导出 `2.0 s 1080x1920 aac`；8 张 1600×1000 截图的 1200px JPEG 在 `e2e-p2/shots/`。

**e2e-wave3.sh — 容器内第 37 步失败（无声卡环境），诊断跑（改两行断言）206/206 步通过**
- 正式跑（HEAD 含 `357fe20`）：`app exit 1`，`script [37] FAIL: assert audio_scrub.device=not_opened: actual "unavailable"`
  （日志 `e2e-wave3/e2e-run1-step37-audio-device.log`；此前已过 37 步、`01_settings_panel` 抓图 nonblank）。
  根因：容器没有音频输出设备（ALSA `cannot find card 0`；app 日志 `audio scrubbing unavailable: no default output
  config: ...`）。`scrub.rs` 打开失败后 `scrub_unavailable` 置位、`device` 报 `unavailable`；`editor.rs:820` 的
  「开关关掉就重置」只在 `scrub.is_some()`（真的打开过流）时执行，所以之后 `device`/`status` 不会回到
  `not_opened`/`off`（macOS 有输出设备时是 `opened` → 关开关 → `not_opened`/`off`）。
  这是环境相关的 app 行为（`editor.rs`/`scrub.rs` 不归本路）：**建议** 音频/U 路在关开关时无条件把
  `scrub_status` 置 `off` 并清 `scrub_unavailable`，这样无声卡容器也能按原脚本跑通；本路**未**改原脚本断言
  （不为容器放宽断言）。
- 诊断跑（容器里临时 sed 两行：设备/状态按无声卡的实际值 `unavailable` / `unavailable: no default output config:
  ...`；**未入库**，证据 `e2e-wave3/e2e-diag-2-asserts-adapted.log`、`shots-watch-diag.log`、`shots/`）：
  rc **0**，57 s：`e2e-wave3 OK: 206 script steps, 8 screenshots`；8 次根抓图全 `YMAX=235 nonblank`；
  LUT 导出像素对比 `mean abs diff 73.711/255, changed pixels 263588/409920`（rc 0）；7 项 settings 文件检查全 ok；
  `out_lut.mp4` 2,017,380 字节 / `out_nolut.mp4` 1,969,041 字节；`cancelled.mp4` 未留下。

## 5. Wayland（headless 合成器，容器内）

脚本 `scripts/linux-wayland-capture.sh`（新增，commit `800e424`/`357fe20`）：在容器里按需装 `cage grim weston`，
`unset DISPLAY`，用 headless Wayland 合成器开 `editroom-app --demo` 窗口并取证。证据 `linux-wayland-capture.log`、
`linux-wayland-demo.png`（1280×720，125,646 字节）。

- **cage（wlroots，`WLR_BACKENDS=headless` + `WLR_LIBINPUT_NO_DEVICES=1` + `WLR_RENDERER=pixman`）+ grim**：
  **成功** — 窗口打开并绘制，grim 截图 1280×720、`YMIN=16 YAVG=60.9049 YMAX=235 SATAVG=20.0017`（`YMAX >= 32`）
  → 判定 `SCREENSHOT-NON-BLANK`。app 日志只有 `MESA: error: ZINK: failed to choose pdev`（无 GPU）与
  `libEGL warning: egl: failed to create dri2 screen`（软件渲染回退），随后照常解码渲染。
  备注：脚本用 `timeout 45 cage ...` 收尾，cage 子进程结束后 cage 自己不退出，所以 `cage_rc=143`（SIGTERM），
  不影响截图（截的是 app 起来后 4–16 s 的帧）。
- **weston --backend=headless**（Ubuntu 24.04 的 weston 13.0.0；backend 名是 `headless`，
  任务书里的 `--backend=headless-backend` 在 weston 13 报 `unknown backend "headless-backend"`，脚本已改用
  `--backend=headless`）：weston 起得来（`no-op renderer SHM`，app 的 WAYLAND_DEBUG 里看到 `xdg_wm_base`
  2 次），但 **GPUI 0.3.0 panic**：`gpui_platform_linux.../linux/platform.rs:380: Wayland compositor does not
  provide wl_seat` —— headless weston 不创建 seat/输入设备，gpui 的 Wayland 后端要求有 `wl_seat`。
  所以 weston headless 作兜底不能承载 editroom-app（cage 能，因为 cage 提供 seat）。
- 未测：Wayland 下的 `--input` 交互（键盘/指针事件）、真实 Wayland 桌面（GNOME/KDE）、`xwayland` 路径；
  cage 的 1280×720 是 wlroots headless 默认输出尺寸（窗口按输出适配）。

## 6. Windows 静态修复与交叉检查（**未在 Windows 实机验证**）

没有 Windows 机器；以下全部是源码改动 + 宿主机上的交叉类型检查/纯函数单测，**不是** Windows 上的构建/运行结论。

**改动**（commit `dda9d33`）
1. `spikes/a-video-to-gpui/src/sysinfo.rs` — `process_cpu_time()` 原来无条件用 `libc::getrusage`/`libc::rusage`
   （libc 的 Windows 模块没有这些，连 `#[cfg(not(unix))] fn timeval(_tv: libc::timeval)` 的签名在 Windows 也编不过）
   → `cargo build --workspace` 在 Windows 会在该 spike 编译失败。现在：unix 仍 `getrusage(RUSAGE_SELF)`；
   windows 调 kernel32 `GetProcessTimes(GetCurrentProcess(), …)`（kernel + user 两个 FILETIME，100 ns 刻度 →
   `duration_from_100ns_ticks`）；其它平台 0。FFI 是两个函数的 `#[link(name = "kernel32")] unsafe extern "system"`
   块，**不新增依赖**（加 `windows-sys` 要改根 `Cargo.toml`/`Cargo.lock`，不在本路文件内；移除条件：spike 再需要更多
   Win32 调用时换 `windows-sys`）。删掉了 `#[cfg(not(unix))] timeval` 桩。测试：
   `filetime_ticks_convert_to_a_duration`（全平台）、`process_cpu_time_is_non_negative_and_monotonic`（unix）。
2. `crates/editroom-export/src/ffmpeg.rs` — `locate_ffmpeg()` 原来只找无 `.exe` 的 `ffmpeg` 与三个 Unix 目录、不查
   `PATH`；`ffprobe_path` 写死 `ffprobe`。现在候选顺序：可执行文件旁边 → 平台已知目录（Unix：`/opt/homebrew/bin`、
   `/usr/local/bin`、`/usr/bin`；Windows：无）→ `PATH` 各项；**Unix 原有 4 个候选顺序不变，末尾新增 PATH 兜底
   （仅绝对项：`.`、`bin`、`..\bin` 这类相对项被丢弃，避免程序以项目目录为 cwd 时执行到用户目录里的同名文件；
   评审 P2-1）**；Windows 名字 `ffmpeg.exe` 再 `ffmpeg`，`PATH` 按 `;` 切（去引号、丢空项、仅绝对项：盘符 `C:\`/`C:/`
   或 UNC）；`ffprobe_path` 保留 `.exe` 后缀（`ffmpeg.exe` → `ffprobe.exe`，按字节后缀判，不会在非 ASCII 文件名上
   切坏 UTF-8）。纯函数 `ffmpeg_candidates` / `split_search_path` / `is_absolute_path_entry` / `known_install_dirs` /
   `ffprobe_sibling` + 4 个新单测（在任何宿主上都跑，Windows 分支用 `windows=true` 参数测）。
   **注意（非本路文件）**：`crates/editroom-render/src/{source_color.rs:314,alpha.rs:61}` 各有一份私有
   `ffprobe_path` 直接 `join("ffprobe")`，Windows 上仍会找不到 `ffprobe.exe`，建议 R 路改成同规则或复用。
3. 路径：
   - `crates/editroom-magic/src/history.rs`：新增 `pub fn home_dir()`（Unix/macOS `$HOME`；Windows `%USERPROFILE%`
     再退回 `$HOME`；空值视为未设），`default_path_from(...)` 纯函数：Windows `%LOCALAPPDATA%\editroom\magic-history.json`
     （Windows 上忽略 `XDG_STATE_HOME`）→ `XDG_STATE_HOME` → macOS `~/Library/Application Support/editroom/...` →
     `~/.local/state/editroom/...` → `./editroom-magic-history.json`。
   - `crates/editroom-mcp/src/util.rs`：`expand_tilde` → `expand_tilde_with(raw, editroom_magic::history::home_dir())`。
   - `crates/editroom-app/src/cli.rs`：`default_export_path` 的兜底目录 → `default_export_folder(home_dir())`
     （`~/Movies`，无 home 时 `./Movies`）。
   - 复用结论：候选 `editroom-settings/src/path.rs`（`pub mod path` 只暴露常量，`platform_path`/`windows_path`/
     `xdg_path`/`macos_path` 都是私有）——不改那个文件（不在本路清单内）就复用不到；于是只加一个共享的
     `home_dir()`（editroom-mcp 与 editroom-app 都依赖 editroom-magic，均改用它），三处不再各写一遍 `HOME`。
     公共 API 快照因此 +1 行 `pub fn home_dir() -> Option<PathBuf>`（`docs/api/PUBLIC-API.md` 已重新生成）。
     与 `editroom-settings` 里私有的 home 解析仍有 3 行级重复；**建议** Leader 让 owning 路由把
     `editroom-settings::path` 的平台目录函数改 `pub`（或抽一个 tiny paths 模块）供三处共用。
   - 测试：`pick_home`（Windows/Unix 两种优先级、空值）、`default_path_from`（Windows/Unix/macOS/无 home/空变量）、
     `expand_tilde_with`、`default_export_folder`/`default_export_path`。
4. `crates/editroom-analysis/src/tags.rs` — 非 Unix 的 `kill_process_group` 原来是空操作。现在 Windows：
   `run_command_status` 用 `creation_flags(CREATE_NEW_PROCESS_GROUP = 0x200)`（常量本地定义；该 crate 不依赖
   `windows` crate），超时/等待出错时 `kill_process_group` 执行 `taskkill /PID <pid> /T /F`（argv 由纯函数
   `kill_process_tree_args` 产出，`#[cfg(not(unix))]` 单测断言）；程序取 `%SystemRoot%\System32\taskkill.exe`
   （存在时；否则退回裸名 —— CreateProcess 会先查当前目录，而 cwd 可以是用户打开的项目文件夹；评审 P2-7）。**差异**：Windows 没有 POSIX 进程组，
   `taskkill /T` 在调用时按父→子关系遍历，父进程已退出而被孤儿化的孙进程不在树里（Unix 的 `kill -KILL -- -<pid>`
   覆盖整个进程组）；这一点写进了文档注释。Unix 路径不变。
5. `scripts/package-windows.ps1` — 原来只拷贝 `avcodec-*.dll` 等 DLL，不拷 CLI。现在把 `bin\ffmpeg.exe`、
   `bin\ffprobe.exe` 拷到 `Editroom.exe` 旁边（`locate_ffmpeg()` 第一个候选位置），缺了打警告；若
   `ffmpeg -version` 的 configuration 行含 `--enable-gpl`/`--enable-nonfree` 则**拒绝**捆绑 CLI 并警告。
   **从未在 PowerShell 上运行过。**
6. `#![cfg(unix)]` 整文件测试**逐个评估**（文件属 analysis 路，未改）：
   - `crates/editroom-analysis/tests/{tagger_provider.rs,config_sources.rs,transcript_provider.rs,clip_tagger.rs}`：
     四个都靠 `tests/common/mod.rs::shell_script`（写 `#!/bin/sh` 脚本并 chmod 755，`#[cfg(unix)]`；
     `transcript_provider.rs:323` 还直接写 `/bin/sh`）做假 CLI → **不能直接放开**；要放开需给 Windows 做一套假 CLI
     夹具（`.cmd` 或测试二进制 helper 模式）。建议 analysis 路在 Windows 机器到位后再做。
   - 其余 `#[cfg(unix)]` 都是单测/单函数级（`editroom-mcp/tests/flow.rs:391`、`editroom-settings/tests/settings_file.rs:459,512`、
     `editroom-editor/tests/fixtures.rs:8`、`editroom-render/src/{reverse.rs,export.rs}`、`editroom-mcp/src/{engine_tests.rs,download.rs}`、
     `editroom-analysis/src/cache.rs`、`editroom-export/src/paths.rs`），不是整文件限制，保持原样。

**宿主机交叉检查**（macOS，rustc 1.100.0，`-j 2`；日志 `/Volumes/DataExt/tmp/editroom-linux/logs/wave4-host-*.log`）
- `cargo check --target x86_64-pc-windows-gnu -p editroom-project -p editroom-audio -p editroom-settings` → **rc 0**（37 s）。
  其余 workspace crate 都（传递）依赖 `editroom-media` → `ffmpeg-sys-next`，本机没有 Windows 版 FFmpeg 头/导入库，
  交叉 check 仍过不去（与 Wave 3 相同，环境限制）。
- 为覆盖改动过的文件，在 `/Volumes/DataExt/tmp/wave4-wincheck` 建了临时交叉检查 workspace（不入库）：
  `wincheck` 用 `#[path]` 引入**真实**的 `spikes/a-video-to-gpui/src/sysinfo.rs` 与 `crates/editroom-mcp/src/util.rs`；
  `analysis-wincheck` 是 `editroom-analysis` 的 `src` 软链 + `editroom-media` 最小桩（签名照抄真实 crate），
  真实编译整个 `editroom-analysis`（含 `tags.rs`）；`export-ffmpeg-wincheck` 引入真实的
  `crates/editroom-export/src/ffmpeg.rs`（桩 `error` 模块）；`editroom-magic` 桩 crate 引入真实的 `history.rs`；
  `editroom-settings` 用软链真实 `src`。命令：
  `cargo check --target x86_64-pc-windows-gnu -p wincheck -p analysis-wincheck -p export-ffmpeg-wincheck -j 2` → **rc 0**（32 s；
  唯一 warning 是临时清单里 `wincheck` 对 `libc` 的 unused dependency，因为 Windows 上 `sysinfo.rs` 不用 libc）。
  这只证明这些文件对 Windows 目标**类型检查通过**，不是链接/运行。

## 7. 宿主机自检（文档提交前）

| 检查 | 结果 |
| --- | --- |
| `CARGO_JOBS=2 scripts/smoke.sh`（macOS 路径，首次构建本 worktree target） | **rc 0**，首次 10m35.81s（370 crate，`-j 2`）；`editroom-app: captured 2940x1846 px, 17338 colours` → `SMOKE OK: window rendered a non-blank frame` |
| `cargo test -p editroom-export -p editroom-magic -p editroom-mcp -p editroom-analysis -p editroom-app -p editroom-spike-a-video -j 2` | **rc 0**，94 s，26 个测试二进制 **414 passed / 0 failed**（含 10 个新单测） |
| `cargo clippy -p <同上 6 个> --all-targets -j 2 -- -D warnings` | **rc 0**，138 s（改 `util.rs` 测试后补跑 `-p editroom-mcp --all-targets` rc 0） |
| `cargo test -p editroom-mcp --lib -j 2`（测试修正后） | **rc 0**，62 passed |
| `cargo fmt --all -- --check` | rc 0 |
| `scripts/api-snapshot.sh --check` | ok（+1 行 `pub fn home_dir`） |
| `python3 scripts/dup-ledger.py --check` | ok（无新重复对） |
| `shellcheck` 改过的脚本（`smoke.sh`、`linux-colima.sh`、`linux-xvfb-capture.sh` 未改、`linux-wayland-capture.sh`、`package-linux.sh`、`e2e-p2.sh`、`e2e-wave3.sh`、`lib/x11-capture.sh`） | 无 error/warning（仅 SC1091 info：source 相对路径不可静态跟随） |
| `scripts/linux-colima.sh --selftest` | 全 PASS（10 个夹具） |

首次构建说明：本 worktree 的 target（`/Volumes/DataExt/tmp/cargo-targets/platform4-3ca8f24b`）是新目录，
按约定在 `wave3-heavy.lock` 内用 `-j 2` 从零编（未用主检出的 target；尝试过 clonefile 复用别的 worktree target，
该目录 `debug/deps` 已被清空，放弃并删掉副本）。

## 8. 未验证 / 风险 / 给 Leader 的事项

- **Windows**：所有改动只做了 `cargo check --target x86_64-pc-windows-gnu` 与宿主机单测，**未在 Windows 实机上
  构建/运行/打包**；`package-windows.ps1` 从未在 PowerShell 上执行；Windows 上 `GetProcessTimes` 的 FFI ABI、
  `taskkill /T /F` 行为、`%USERPROFILE%`/`%LOCALAPPDATA%` 路径都靠源码核对。
- **Linux 打包**：未产出 AppImage（容器里没有 `appimagetool`，未下载未固定的二进制）；打包的 LGPL CLI 依赖宿主
  系统的 `libopenh264.so.7`（系统前缀未收进 AppDir，干净机器需另装/另打包，涉及 OpenH264 许可与专利口径）；
  release 二进制带完整 debuginfo（303 MB / tar.gz 71 MB）；图标是占位图；`AppDir` 校验里的无头导出是 **StreamCopy**
  remux（编码器路径另外用包内 CLI `-c:v libopenh264` 验证过：exit 0，126,631 字节）；打包的 GUI 检查是在同一个
  容器（系统库齐全）里做的，不是干净环境。
- **Wayland**：只测了 headless cage（成功截图）与 headless weston（GPUI panic：无 `wl_seat`）；真实 Wayland 桌面、
  输入事件未测。weston 13 的 backend 名是 `headless` 而不是 `headless-backend`。
- **e2e-wave3**：容器内按原脚本在第 37 步因无声卡失败（见 §4）；诊断跑通过 206/206 步。建议音频/U 路修
  `editor.rs` 关开关时的重置（`scrub_unavailable` 清空、`scrub_status = "off"` 无条件执行），修后原脚本在无声卡
  环境也应通过；另建议 U 路在 `script_key` 把非 macOS 的 `cmd` 映射成 `control`。
- **render 的两个私有 `ffprobe_path`**（`source_color.rs`、`alpha.rs`）在 Windows 上仍会找 `ffprobe` 而非
  `ffprobe.exe`（非本路文件）。
- **需要改清单外文件而没改的**：`crates/editroom-app/src/content.rs`（`command_for_keystroke`/`script_key` 的
  `cmd`→`control`）、`crates/editroom-app/src/backend/editor.rs` + `editor/scrub.rs`（无声卡时关开关不重置）、
  `crates/editroom-render/src/{source_color.rs,alpha.rs}`（`ffprobe_path`）、`crates/editroom-settings/src/path.rs`
  （私有 home 解析难复用）、`crates/editroom-analysis/tests/*.rs`（整文件 `#![cfg(unix)]`）。
- 宿主机 5 位成员同时在编译，VM 门禁/打包耗时数字含并发负载影响；本路在 VM 跑构建时未在宿主机起 cargo。

## 9. 写前检索 / 复用结论

- `scripts/linux-xvfb-capture.sh`：`import` + `xwininfo` + `signalstats YMAX >= 32` 的做法沿用，抽到
  `scripts/lib/x11-capture.sh` 给 smoke 与 E2E 共用（原脚本未改、仍可单独复跑）；不复用它的整脚本（它写死 wave3
  证据目录与 `--demo` 流程）。
- `scripts/lib/target-dir.sh`：宿主脚本选外盘 target 的既有约定，沿用；容器内路径固定用 `CARGO_TARGET_DIR`。
- 容器内 FFmpeg：复用 Wave 3 的 `/opt/ffmpeg`（产品链接 LGPL）与其 SHA-256 固定的源码 tarball 来编
  `/opt/ffmpeg-cli`（LGPL + libopenh264）；不重编 `/opt/ffmpeg-test`（GPL，测试 CLI）。
- `editroom-settings/src/path.rs`：见 §6 第 3 条（私有，无法不改文件复用）。
- `editroom-magic` 历史 / `editroom-mcp` tilde / `editroom-app` 导出目录：三处各自读 `$HOME`，现在共用
  `editroom-magic::history::home_dir()`。
- Windows 进程树结束：`taskkill` 是系统自带工具，不引入 `windows` crate（该 crate 的依赖清单不在本路文件内）；
  `GetProcessTimes` 同上（两函数 FFI）。
- 未新增任何第三方依赖；`Cargo.lock` 未变。

## 11. 独立评审（ACCEPT WITH CHANGES）后的修改与重跑（2026-12-20 00:12–01:00 CST）

评审文件：`/Volumes/DataExt/tmp/review-wave4-platform4.md`（无 P0，1 条 P1 + P2）。按清单逐项修复并提交（见上表）。

**合并 main**（`5bb4312`，main 到 `f694124`）：`scripts/smoke.sh`、`scripts/e2e-p2.sh`、`scripts/e2e-wave3.sh` 三处冲突，保留 main 的
「先 `cd "$repo"` 再 source `lib/target-dir.sh`」顺序（smoke 的 `lib_dir` 改用 `$repo/scripts/lib`）并把本分支 Linux
块接在后面；`crates/editroom-analysis/src/tags.rs`（main 改 `static_path_identity`）自动合并；`docs/api/PUBLIC-API.md`
重新生成后 `--check` 通过（含 main 的 `MAX_WHISPER_TIMEOUT_SECS`/`static_path_identity` 与本分支的 `home_dir`）。

**评审项处置**
- **P1-1**（已修，`801f39b`）：新增 `x11_e2e_check_shots <plan> <watch_log>` —— `shots-watch.log` 任一行第 5 列不是
  `nonblank`（BLANK / skipped / missed）或 `nonblank` 记录数 ≠ plan 行数即返回 1，并打印问题行；`e2e-p2.sh`、
  `e2e-wave3.sh` 在 `cat` 之后调用并折进 `fail=1`（另打一行 `e2e-p2/wave3 FAIL: a Linux capture is blank, skipped or missed`）。
  本地用 5 个夹具自测（good rc 0；blank/skip/missed/missing rc 1）。
- **P2-6**（已修，同提交）：watcher 发现已越过（`ok_count > plan_idx`）时记 `…	missed	late by N step(s)`，不再把过期画面
  当本步截图（该行也被上面的判定判红）。
- **P2-4**（已修，`276fbca`）：smoke Linux 分支记录启动前已有的 `editroom-rs` 窗口 id，等一个**新**的、标题精确等于
  `editroom-rs` 的窗口（`x11_window_ids` 按 `xwininfo` 的 `"editroom-rs":` 精确匹配），`import -window <id>` 只抓应用
  窗口本身（不再是根窗口：壁纸/别的窗口不再造成误过，桌面动画不再造成误败；非合成桌面下被别的窗口完全遮住时
  XGetImage 拿到的是遮挡后的像素——已在注释写明）。容器门禁里实测 `SMOKE OK: … window grab settled after 8s and is
  non-blank (YMAX=235 YAVG=64.1074)`（1480×940 窗口，非 1600×1000 根）。
- **P2-5**（已修）：`smoke.sh` 头注改「three grabs in a row」；`x11_mean_abs_diff` 的 `compare` 加 `|| true`（`compare`
  只要图不同就退出 1，之前只靠调用处的 `||` 没炸）、尺寸不同打印 `255.000`（与驱动 `mean_abs_diff` 一致）、注释写明
  ImageMagick MAE 含 alpha 而驱动只算 RGB（本路抓图是 24-bit RGB，无 alpha，口径一致）。
- **P2-2**（已修，`e5d96fc`）：`package-linux.sh` 的 `configuration:` 行为空（ffmpeg 跑不起来/不是 ffmpeg）时拒绝捆绑并告警
  （fail closed）；`package-windows.ps1` 用 `@(… | Select-String …) -join "`n"` 修 `$null.ToString()` 报错，空串同样拒绝；
  两个脚本头注写明被捆的 FFmpeg 共享库/DLL 前缀未做许可校验。容器实测 GPL 前缀
  （`FFMPEG_CLI_PREFIX=/opt/ffmpeg-test`）→ `warning: /opt/ffmpeg-test/bin/ffmpeg is a GPL/nonfree build; ffmpeg/ffprobe
  NOT bundled`，`usr/bin/` 只剩 `editroom-app`（`package-linux-gpl-guard.log`）；换回 LGPL CLI 前缀后正常
  （`package-linux-review.log`：rc 0，91 s，tar 74,607,580 B，verify 全绿，`ffprobe /usr/local/bin/ffprobe`）。
- **P2-3**（已修，同提交）：`ffprobe` 缺失时告警（不再 `|| true` 静默）；verify 的 probe 依次用 fixture ffmpeg 同目录的
  `ffprobe` → AppDir 的 `usr/bin/ffprobe` → PATH，都没有则明确失败而不是误报「没有视频流」。
- **P2-1**（已修，`eaccdd4`）：`split_search_path` 丢弃相对项（`.`、`bin`、`..\bin`），绝对性按目标平台拼写判断
  （`/…`、`C:\`/`C:/`、UNC；裸盘符 `C:ffmpeg` 算相对）——新单测 `relative_path_entries_are_dropped`；REPORT 措辞改为
  「Unix 原有 4 个候选顺序不变，末尾新增 PATH 兜底（仅绝对项）」。
- **P2-7**（已修，同提交）：`taskkill_program()` 用 `%SystemRoot%\System32\taskkill.exe`（存在时），否则退回裸名。
- **P2-8**（已做）：合并后首次完整 8 门禁（run3，HEAD `5bb4312` 之前的工作树、main 已合入）**test 101**：7/8 绿，两个
  **main 侧新测试**在容器里失败（不属本路文件；日志 `linux-colima-run3-console.log`、`linux-colima-run3-test.log`）：
  1. `editroom-media video::tests::a_mid_stream_colour_change_rebuilds_the_scaler`：`frame 0: mean RGB (255.0, 24.0, 0.0)`。
     根因是**门禁环境**（本路 `linux-colima.sh` 的 `FFMPEG_BIN=/usr/bin/ffmpeg` = Ubuntu apt FFmpeg 6.1.1）：6.1.1 的
     `-colorspace bt709` 只写标签、不改 RGB→YUV 转换矩阵（实测产出 fixture 的 `color_primaries=unknown`），解码出绿色 24；
     容器里的测试 CLI `/usr/local/bin/ffmpeg`（8.1.4，`locate_ffmpeg()` 找到的同一个）建的 fixture 该测试通过（单独复跑
     1 passed）。已改 `linux-colima.sh` 的 `FFMPEG_BIN=/usr/local/bin/ffmpeg`（`faf8d16`），并保留 apt CLI 的说明。
  2. `editroom-analysis tests/tagger_provider.rs::command_tagger_failure_and_timeout_are_reported`：
     `Io("spawn …/slow-tagger: Text file busy (os error 26)")` —— virtiofs 上「写完脚本立刻 exec」的 ETXTBSY 偶发；
     单独复跑 3 次全过，test 单独重跑一轮全 workspace **1034 passed / 0 failed**。main 侧夹具的健壮性问题（非本路文件），
     **建议** A 路在 `shell_script` 后用重试/先 open+close 或把假 CLI 写成已存在文件；本路未改。
- **最终 HEAD 的 8 门禁重跑（run4，HEAD `faf8d16`）**：**全 0**（`linux-colima.log`、`linux-colima-run4-console.log`、
  `linux-colima-run4-test.log`，整轮 1m19.5s）：
  fetch 1s / fmt 1s / build 0s / test 66s（**1034 passed, 0 failed**）/ clippy 1s / clippy-evidence 0s / gen-media 0s /
  smoke 9s（`SMOKE OK: window appeared after 0s, window grab settled after 8s and is non-blank (YMAX=235 YAVG=64.1074)`）；
  裁决 `all 8 gates present exactly once and exit 0`。run3 的 test 编译（合并 main 后 570s）与 build（380s）已在 run3 完成，
  run4 是缓存后的复跑。
- **e2e-p2 重跑（最终 HEAD，带新的抓图判定）**：rc 0，217 s，`e2e-p2 OK: 89 script steps, export 1660346 bytes,
  8 screenshots`，9 次根抓图全 `235 nonblank`（`x11_e2e_check_shots` 实测通过），`compare-shot 03_before_grade: mean abs
  diff 1.780 (min 0.2)`（证据 `e2e-p2/e2e.log`、`e2e-p2/shots-watch.log`、`e2e-p2/console-final-head.log`）。
- **宿主机自检（合并 + 评审修改后）**：`cargo test -p editroom-export -p editroom-analysis -p editroom-mcp -p editroom-magic
  -p editroom-app -j 2` → **425 passed / 0 failed**（含新测 `relative_path_entries_are_dropped`）；`cargo clippy` 同五 crate
  `--all-targets -- -D warnings` rc 0；`cargo fmt --all -- --check` rc 0；`scripts/api-snapshot.sh --check` ok；
  `dup-ledger.py --check` ok；7 个脚本 `shellcheck -S warning` rc 0；`linux-colima.sh --selftest` 全 PASS；
  macOS `CARGO_JOBS=2 scripts/smoke.sh` rc 0（`SMOKE OK: window rendered a non-blank frame`）；`cargo check --target
  x86_64-pc-windows-gnu`（project/audio/settings + 临时交叉检查 workspace，含改后的 `tags.rs`/`ffmpeg.rs`）rc 0。

## 10. 磁盘与清理（2026-12-20 00:12 CST）

- `COLIMA_HOME=/Volumes/DataExt/tmp/colima colima stop` → `The instance colima has shut down`（VM 数据保留外盘，
  下次 `colima start` 复用容器 `editroom-linux` 里的 `/opt/ffmpeg`、`/opt/ffmpeg-test`、`/opt/ffmpeg-cli` 与 cargo 缓存）。
  确认没有遗留的 `editroom-app`/`Xvfb`/`cage`/`weston` 进程或运行中的容器（`docker ps` 停止前只有 `editroom-linux`；
  结束后仍看到的 `limactl hostagent`（siptest）与 `colima daemon` 不是本路的，`cargo check -p editroom-app` 是别路成员的）。
- 外盘占用（评审修改后再次 `colima stop`，2026-12-20 00:57 CST）：`/Volumes/DataExt/tmp/colima` **10G**；
  `/Volumes/DataExt/tmp/editroom-linux` **26G**（`vm/target/debug` 22G、`vm/target/release` 3.0G、`dist` 407M = AppDir +
  tar 75M + verify）；`/Volumes/DataExt/tmp/cargo-targets/platform4-3ca8f24b` **7.9G**；临时交叉检查 workspace
  `/Volumes/DataExt/tmp/wave4-wincheck`（源码 68K + target，可删；保留以便复现）。
- `df -h`（结束时）：内盘 `/` **30Gi 可用**（开始时 27Gi；本任务未往内盘写构建产物）；外盘 `/Volumes/DataExt`
  **457Gi 可用**；`colima stop` 后无 `editroom-app`/Xvfb/cage/weston 进程，容器只有停止前的 `editroom-linux`。
- 入库证据：`docs/evidence/p2/wave4-platform/`（`REPORT.md`、`FULL-PARITY-NOTES.md`、`linux-colima*.log`、
  `package-linux.log`、`package-inspect.log`、`linux-package-window.jpg`、`linux-wayland-capture.log`、
  `linux-wayland-demo.png`、`e2e-p2/`、`e2e-wave3/`、`mcp-case-test-ext4.log`）。
- 原始日志（不入库、外盘）：`/Volumes/DataExt/tmp/editroom-linux/logs/wave4-*`、`package-linux.log`、
  `e2e-*-console.log`、`wayland-*`。

