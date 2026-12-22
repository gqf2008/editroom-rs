# Linux 自包含打包与图标重跑（release-linux15，未发布）

> 分支 `team/release-linux15`，基点 main `157ba6c`。本目录只保存文本日志与小尺寸截图；AppDir、tar.gz、构建目录和 VM 都在外盘，**没有发布、推送或打 tag**。

## 1. 范围与写前检索

- 复用 `scripts/linux-colima.sh` 的 Ubuntu 24.04 arm64、Rust 1.100.0、固定 SHA-256 的 FFmpeg 8.1.4 源码与 `/opt/ffmpeg` LGPL 构建；
  复用 `scripts/package-linux.sh` 的 AppRun、CLI LGPL 守卫、X11 抓图和 `scripts/lib/x11-capture.sh` 非空白判定。
- 只替换旧脚本按 `/lib`/`/usr/lib` 整体排除系统库的 bundling 逻辑；不重写应用、不新增 Rust/第三方依赖、不改公开 API。
- 包根、hicolor 与 X11 窗口图标都取 `icon_256x256@1x.png`；X11 属性由 GPUI 0.3.0 既有 `WindowOptions.icon` 产生，最终用 `xprop -len 1000000` 逐像素核对（见 §5）。

## 2. 实现

- `4a04f5a`：以 soname 白名单替代路径排除；App、ffmpeg、ffprobe 分别 `ldd`，所有非基础系统库收进 `usr/lib` 并递归扫描；记录三份来源/解析清单；x264/x265/libxvid/libvmaf fail-closed。
- `de79f58`：App 的 `/opt/ffmpeg` 与 CLI 的 `/opt/ffmpeg-cli` 同 soname 但配置不同；仅在 CLI LGPL 守卫通过后统一采用 CLI 前缀的 FFmpeg 库，防止混用或静默覆盖。
- 打包后检查三个入口无 `not found`，且每个非白名单库都解析到 AppDir `usr/lib`；检查 `.desktop` 的 `Icon=editroom-app` 与两处 PNG 逐字节等于源 AppIcon；无头导出额外要求 stdout 为 0 B。
- 产物仍由既有 AppRun 设置 `LD_LIBRARY_PATH=$here/usr/lib`，没有为 AppImage 改其它行为。
- 图标诊断过程中曾误把 `xprop` 的默认摘要/250,000 字节读取上限当成 256 px 属性超限，做了 128 px 临时改动 `4f577a0`；改用原始 CARDINAL 数组、`-len 1000000` 核实 256 px 的 65,538 项全部正确后，`4bca0b8` 恢复 256 px。该试改已撤销，最终保留 256 px 窗口图标。


## 3. 环境与 FFmpeg 构建

- colima 0.10.1，独立 `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15`，4 vCPU / 6 GiB / 40 GiB 数据盘，aarch64，virtiofs。
- colima-core v0.10.1 arm64 镜像经 GitHub API 下载；release 元数据与本地文件均为 SHA-256 `ebda80e7e1b8220a4c1cd27dde2c90643ce4db58af44723195aaf8fd7b54ecec`、357,826,560 B。
- Docker Hub 在本网络超时，Ubuntu 24.04 改从 Ubuntu 官方 AWS ECR 拉取；digest `sha256:f528130bb87ae2c55775462176ce57177008b21d705c54b93964ac915db789fe`。
- Ubuntu 24.04 arm64；`rustc 1.100.0 (0ef1bc386 2026-11-09)`、`cargo 1.100.0 (3acc79c0c 2026-11-05)`。VM 访问 static.rust-lang.org 超时，故在宿主下载官方 `rust`/`rustfmt`/`clippy` aarch64 组件，逐一对官方 `.sha256` 校验后安装（`rust-component-sha256.txt`、`rust-install.log`）；没有更换版本。
- Cargo.lock 依赖先复用宿主缓存到本任务外盘 CARGO_HOME，再在宿主和容器分别执行 `cargo fetch --offline --locked --target aarch64-unknown-linux-gnu`，均 exit 0；容器构建设 `CARGO_NET_OFFLINE=true`。
- `/opt/ffmpeg`：FFmpeg 8.1.4 共享库，`--disable-gpl --disable-nonfree --disable-version3 --disable-static --enable-shared`，pkg-config 五个库均为 8.1.4；完整 `-buildconf` 与 `ldd libavcodec` 在 `ffmpeg-lgpl-inspect.log`。
- `/opt/ffmpeg-cli`：同一已校验源码，上述 LGPL 开关加 `--enable-libopenh264`，构建/产物检查见 §4。OpenH264 包版本与依赖原件在日志中记录。
- 供应链残余：Ubuntu 官方 ECR 标签镜像实际 digest 已入库；Rust 组件逐个按 static.rust-lang.org 官方 `.sha256` 校验（clippy 文件经 rsproxy 镜像取，因为官方站速慢），未运行未校验的安装脚本；apt 包按 Ubuntu 24.04 仓库当时版本解析，未另建完整 apt 快照。

## 4. 打包与运行验证

- 产物：`Editroom-0.1.0-linux-aarch64.tar.gz` **79,866,622 B**，sha256
  `93b30b2dbb61b6928fab72e9899ddd47f6b78600382d8d2ce6d04e8b8daa64d1`；AppDir 329M（`editroom-app`
  314,366,120 B、`ffmpeg` 461,032 B、`ffprobe` 264,400 B、`usr/lib` 23 个普通库）。证据 `package-inspect.log`；
  manifest 的 forbidden rows = 0，OpenH264 行来源 `/lib/aarch64-linux-gnu/libopenh264.so.7`。
- 打包脚本最终 `package-linux.log` rc 0：三个入口 `ldd` 无缺失、所有非基础库在 AppDir；AppRun 无头导出 exit 0
  （h264 320×180、2.0 s、65,197 B、stdout 0 B）；Xvfb 窗口非空白（根抓图 YMAX=227）。
- **干净无 FFmpeg Ubuntu**（`clean-container/`，六个步骤 rc 全 0）：`--network none` 下确认系统
  `no-system-ffmpeg`、`no-system-ffprobe`、`no-system-openh264`；三入口 `packaged-ldd.stdout` 无 `not found`，
  ffmpeg 的 OpenH264 解析到 `/opt/editroom/usr/lib/libopenh264.so.7`；`AppRun --new --import --append --export`
  exit 0、65,197 B、stdout 0 B；包内 `ffprobe` 报 h264 320×180 2.0 s；包内 `ffmpeg -buildconf` 只有
  `--disable-gpl --disable-nonfree --disable-version3 ... --enable-libopenh264`；`-c:v libopenh264` 编码 exit 0、
  129,047 B。另 `ldd-bundled-aarch64.txt` 与 `package-verify/` 保留脚本内校验原始输出。

## 5. 图标与窗口

- `.desktop`：`Icon=editroom-app`；AppDir 根 `editroom-app.png` 与
  `usr/share/icons/hicolor/256x256/apps/editroom-app.png` 均为 256×256、70,369 B、sha256 `7dbd4a56…165f`，与源
  `icon_256x256@1x.png` 逐字节相同（`package-inspect.log`、`source-icon.txt`）。
- X11（Xvfb）：最终窗口 1480×940，抓图 `YMAX=227 YAVG=59.3034`（`linux-x11-window.jpg`、`x11/`）；`_NET_WM_ICON`
  用 `xprop -len 1000000 -f _NET_WM_ICON 32c` 读原始 CARDINAL：**65,538 项 = 2 个尺寸 + 256×256 像素**，
  `pixel_argb_exact_match=True`（`x11/icon-check.txt`、`x11/xprop-net-wm-icon-raw.txt`）。窗口图标大小仍 256 px，
  没有产品代码改动净差异；`4f577a0` 的 128 px 试改已由 `4bca0b8` 恢复。
- **验证工具陷阱（保留作反面记录）**：默认 `xprop _NET_WM_ICON` 对图标只打印摘要，256 px 初始脚本误读为空；
  默认长度又把原始数组截在 62,500 项（`diagnostic-xprop-*`、`diagnostic-xprop-default-limit-62500.txt`）。去掉摘要、
  提高 `-len` 后证实完整属性一直正确；不能把工具截断当作应用缺陷。Wayland 忽略窗口图标属 GPUI 设计，记录不测。

## 6. 门禁

macOS（Rust 1.100.0，外盘 target，`CARGO_JOBS=3 scripts/gates.sh`）最终 HEAD `4bca0b8`（文档/证据未提交 2 项）：**10/10 exit 0**，78 个测试套件 **1493 passed / 0 failed**；build 6s、test 155s、clippy 2s、fmt 2s、build-evidence 4s、clippy-evidence 3s、api/dup 0–1s、smoke 8s。smoke 具体帧为 2940×1846、202094 colours。临时 `.media` 符号链接已由 trap 删除。原始结果在 `gates/summary.txt` 与逐项日志。

Linux：本轮**未重跑全量 workspace 门禁**（独立 VM 无法访问 Docker Hub/static.rust-lang.org 等，Rust/FFmpeg/cargo 缓存已在宿主校验后显式挂入；只做了 release 构建与最终打包/运行验证）。因此不把历史 Wave 4 的 1034 passed 当成本轮结果。Linux release 编译出现的 7 条 `dead_code` 警告（`editroom-platform::termination` 6 + `editroom-app` 1）只记风险，不属本路文件；如随后在该环境跑 `clippy -D warnings` 可能被这些 Linux cfg 下的警告判红。

## 7. AppImage

容器内 `appimagetool` 不在 PATH，`apt-cache policy appimagetool appimagekit` 与精确 `apt-cache search` 均无候选（`appimagetool-availability.txt`）。本机也没有现成固定版本工具，因此只产出 AppDir + tar.gz，**未产出 AppImage，未下载未固定二进制**。AppImage 运行需要 FUSE 一项仍属未验证。

## 8. 未验证 / 风险

- 真实不装 FFmpeg 的 Linux 实体机、其它发行版/架构、真实桌面双击尚未验证；干净容器与实体机不能混为一谈。
- Wayland 窗口图标仍按 GPUI 设计忽略；本轮图标属性检查限 X11/Xvfb。
- AppImage 若产出，其运行仍需要 FUSE；若未产出，原因见 §7。
- release 二进制仍带完整 debuginfo；包体积在 §4 记录。
- `ldd` 闭包不覆盖运行期 `dlopen` 的 GPU/桌面驱动；本轮自包含目标是应用与 FFmpeg/OpenH264 共享库，不是脱离 Linux 图形/音频系统。
- OpenH264 已随包，但其许可证/专利通知与完整再分发合规文本仍需发布前补齐；本轮不是发布验收。

## 9. 清理与复现

- 本任务独立实例 `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15` 已 `colima stop`（rc 0，日志 `colima-stop.log`；随后 `colima status` rc 1「not running」），VM 数据保留在外盘；没有操作其它 colima 实例。所有构建/容器/目标目录都在外盘：colima 5.4G、LINUX_DIR 11G、宿主 target 7.9G，结束时 `/Volumes/DataExt` 818Gi 可用。
- 复现要点：`FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=<外盘>/vm/target CARGO_JOBS=3 scripts/package-linux.sh`（Rust 1.100.0、Ubuntu 24.04 arm64）；干净容器/窗口/图标脚本与原始输出在工作时的 `/Volumes/DataExt/tmp/editroom-release-linux15/` 外部目录，入库副本为 `clean-container/`、`x11/` 与本报告；未把 AppDir、tar.gz 或任何构建产物入库。
