# Linux 自包含打包与图标重跑（release-linux15，未发布）

> 分支 `team/release-linux15`，基点 main `157ba6c`；已合入 main `d440a65`（合并提交 `68c4479`），随后按独立评审 ACCEPT WITH CHANGES 完成复核修订（代码 `cefb9e3`，§10）。本目录只保存文本日志、小尺寸截图与许可原文；AppDir、tar.gz、构建目录和 VM 都在外盘，**没有发布、推送或打 tag**。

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
- `68c4479`：合入 main `d440a65`（root MIT `LICENSE`、Windows 自包含打包与验证清单）；随后 `cefb9e3` 落地评审 P1/P2/P3：许可/source offer、GPL 守卫、strip、patchelf RUNPATH、manifest/白名单、CLI copy fail-closed、容器脚本记录 `/opt/ffmpeg-cli` 构建。


## 3. 环境与 FFmpeg 构建

- colima 0.10.1，独立 `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15`，4 vCPU / 6 GiB / 40 GiB 数据盘，aarch64，virtiofs。
- colima-core v0.10.1 arm64 镜像经 GitHub API 下载；release 元数据与本地文件均为 SHA-256 `ebda80e7e1b8220a4c1cd27dde2c90643ce4db58af44723195aaf8fd7b54ecec`、357,826,560 B。
- Docker Hub 在本网络超时，Ubuntu 24.04 改从 Ubuntu 官方 AWS ECR 拉取；digest `sha256:f528130bb87ae2c55775462176ce57177008b21d705c54b93964ac915db789fe`。
- Ubuntu 24.04 arm64；`rustc 1.100.0 (0ef1bc386 2026-11-09)`、`cargo 1.100.0 (3acc79c0c 2026-11-05)`。VM 访问 static.rust-lang.org 超时，故在宿主下载官方 `rust`/`rustfmt`/`clippy` aarch64 组件，逐一对官方 `.sha256` 校验后安装（`rust-component-sha256.txt`、`rust-install.log`）；没有更换版本。
- Cargo.lock 依赖先复用宿主缓存到本任务外盘 CARGO_HOME，再在宿主和容器分别执行 `cargo fetch --offline --locked --target aarch64-unknown-linux-gnu`，均 exit 0；容器构建设 `CARGO_NET_OFFLINE=true`。
- `/opt/ffmpeg`：FFmpeg 8.1.4 共享库，`--disable-gpl --disable-nonfree --disable-version3 --disable-static --enable-shared`，pkg-config 五个库均为 8.1.4；完整 `-buildconf` 与 `ldd libavcodec` 在 `ffmpeg-lgpl-inspect.log`。
- `/opt/ffmpeg-cli`：同一已校验源码，上述 LGPL 开关加 `--enable-libopenh264`，构建/产物检查见 §4。OpenH264 包版本与依赖原件在日志中记录。
- 供应链残余：Ubuntu 官方 ECR 标签镜像实际 digest 已入库；Rust 组件逐个按 static.rust-lang.org 官方 `.sha256` 校验（clippy 文件经 rsproxy 镜像取，因为官方站速慢），未运行未校验的安装脚本；apt 包按 Ubuntu 24.04 仓库当时版本解析，未另建完整 apt 快照。

## 4. 打包与运行验证（复核修订后最终产物）

- 最终产物：`Editroom-0.1.0-linux-aarch64.tar.gz` **34,272,979 B**，sha256
  `f40bfa4e1aa5b8214bf1800fe0ef9350e7998a335e7b09b8cc68757b51ba3084`；AppDir 88M；`usr/lib` 23 个普通库
  （manifest 与目录集合完全一致，forbidden rows = 0；`libopenh264.so.7` 来自 `/lib/aarch64-linux-gnu/`）。
- 暂存副本 `strip --strip-debug`：`editroom-app` 314,366,120 B → **54,743,160 B**，sha256
  `0b7aeeb7…dbac` → `9a8dccb4…119e`；target/release 原二进制保留 debuginfo。`ffmpeg` 461,032 B、`ffprobe`
  264,400 B。证据 `package-linux.log`、`package-inspect.log`、`tar-entries.txt`。
- 许可合规负载在 tar 前生成并 fail-closed 校验：`usr/share/licenses/editroom/` 8 个文件（tar 有 9 条含目录）：
  `Editroom-LICENSE`（1081 B）、`AppIcon-LICENSE.txt`（1076 B）、`FFmpeg-LICENSE`（4346 B）、
  `FFmpeg-COPYING.LGPLv2.1`（26517 B）、`FFmpeg-SOURCE-OFFER.txt`（1823 B，8.1.4、源码 SHA-256、真实 CLI
  version/configuration）、`OpenH264-COPYING`（4642 B，Ubuntu copyright 含 BSD-2-Clause 全文）、
  `OpenH264-SOURCE-OFFER.txt`（693 B，openh264 2.4.1+dfsg-1 Ubuntu 源包与上游地址）、`THIRD-PARTY-NOTICES.txt`
  （1607 B，23 库许可名清单；未知库名判失败）。原文、字节与哈希见 `licenses/`、`license-files.log`、
  `tar-license-entries.txt`。
- RUNPATH（`runpaths.log`）：`usr/bin/ffmpeg` 与 `ffprobe` 为 `$ORIGIN/../lib`；`usr/lib` 全部 23 个库为
  `$ORIGIN`（含 `libxcb → libXau/libXdmcp` 传递依赖）。打包脚本和容器内 `env -u LD_LIBRARY_PATH ldd usr/bin/ffmpeg|
  ffprobe` 都自包含；干净容器直接运行两 CLI `-version` 均 exit 0，输出 `ffmpeg/ffprobe version 8.1.4`。
- 三个入口 `ldd` 无缺失；AppRun 无头导出 exit 0（h264 320×180、2.0 s、65,197 B、stdout 0 B）。打包窗口
  Xvfb 非空白（根抓图 YMAX=227）。
- **干净无 FFmpeg Ubuntu**（`clean-container/`，11 步 rc 全 0）：`--network none` 确认系统
  `no-system-ffmpeg`/`no-system-ffprobe`/`no-system-openh264`；直接 CLI ldd/version/`-c:v libopenh264`
  （129,047 B）均无需 `LD_LIBRARY_PATH`。AppRun 导出与包内 ffprobe 成功；**强制重编码** `--select 0 --split 1`
  stderr 明确 `Reencode { video_encoder: "libopenh264" }`，输出 h264 1920×1080、2.0 s、**2,887,801 B**
  （`out-reencode.mp4`，脚本连 App 进程一起在干净容器内运行）；包内 `-buildconf` 仅 LGPL/OpenH264。
- 负向 GPL 守卫（`gpl-guard-failclosed.log`）：`FFMPEG_CLI_PREFIX=/usr` 的 Ubuntu GPL `ffmpeg` 使 package-linux.sh
  **exit 1**（配置含 `--enable-gpl`），未产出/覆盖成功包；守卫同时拒绝 postproc/fdk-aac/xavs/vidstab 等 soname，
  并检查 app-linked FFmpeg 前缀配置与 libavcodec 内嵌标记。`ffmpeg-source-sha256.txt` 保留 expected/actual/match=true。

## 5. 图标与窗口

- `.desktop`：`Icon=editroom-app`；AppDir 根 `editroom-app.png` 与
  `usr/share/icons/hicolor/256x256/apps/editroom-app.png` 均为 256×256、70,369 B、sha256 `7dbd4a56…165f`，与源
  `icon_256x256@1x.png` 逐字节相同（`package-inspect.log`、`source-icon.txt`）。
- X11（Xvfb）：最终窗口 1480×940，抓图 `YMAX=227 YAVG=59.3034`（`linux-x11-window.jpg`、`x11/`）；`_NET_WM_ICON`
  用 `xprop -len 1000000 -f _NET_WM_ICON 32c` 读原始 CARDINAL：**65,538 项 = 2 个尺寸 + 256×256 像素**，
  `pixel_argb_exact_match=True`（`x11/icon-check.txt`、`x11/xprop-net-wm-icon-raw.txt`；最终 strip 包复跑一致）。窗口图标大小仍 256 px，
  没有产品代码改动净差异；`4f577a0` 的 128 px 试改已由 `4bca0b8` 恢复。
- **验证工具陷阱（保留作反面记录）**：默认 `xprop _NET_WM_ICON` 对图标只打印摘要，256 px 初始脚本误读为空；
  默认长度又把原始数组截在 62,500 项（`diagnostic-xprop-*`、`diagnostic-xprop-default-limit-62500.txt`）。去掉摘要、
  提高 `-len` 后证实完整属性一直正确；不能把工具截断当作应用缺陷。Wayland 忽略窗口图标属 GPUI 设计，记录不测。

## 6. 门禁

macOS（Rust 1.100.0，外盘 target，`CARGO_JOBS=3 scripts/gates.sh`）最终干净树 **HEAD `f61dd75`（uncommitted files: 0）**：**10/10 exit 0**，78 个测试套件 **1493 passed / 0 failed**；build 1s、test 98s、clippy 1s、fmt 1s、build-evidence 0s、clippy-evidence 1s、api/dup 0–1s、smoke 6s（`GATES GREEN`）。临时 `.media` 符号链接已由 trap 删除。原始结果在 `gates/summary.txt` 与逐项日志。

Linux：本轮**未重跑全量 workspace 门禁**（独立 VM 无法访问 Docker Hub/static.rust-lang.org 等，Rust/FFmpeg/cargo 缓存已在宿主校验后显式挂入；只做了 release 构建与最终打包/运行验证）。因此不把历史 Wave 4 的 1034 passed 当成本轮结果。Linux release 编译出现的 7 条 `dead_code` 警告（`editroom-platform::termination` 6 + `editroom-app` 1）只记风险，不属本路文件；如随后在该环境跑 `clippy -D warnings` 可能被这些 Linux cfg 下的警告判红。

## 7. AppImage

容器内 `appimagetool` 不在 PATH，`apt-cache policy appimagetool appimagekit` 与精确 `apt-cache search` 均无候选（`appimagetool-availability.txt`）。本机也没有现成固定版本工具，因此只产出 AppDir + tar.gz，**未产出 AppImage，未下载未固定二进制**。AppImage 运行需要 FUSE 一项仍属未验证。

## 8. 未验证 / 风险

- 真实不装 FFmpeg 的 Linux 实体机、其它发行版/架构、真实桌面双击尚未验证；干净容器与实体机不能混为一谈。
- Wayland 窗口图标仍按 GPUI 设计忽略；本轮图标属性检查限 X11/Xvfb。
- AppImage 若产出，其运行仍需要 FUSE；若未产出，原因见 §7。
- release 二进制仍带完整 debuginfo；包体积在 §4 记录。
- `ldd` 闭包不覆盖运行期 `dlopen` 的 GPU/桌面驱动；本轮自包含目标是应用与 FFmpeg/OpenH264 共享库，不是脱离 Linux 图形/音频系统。
- Linux 包已在 `usr/share/licenses/editroom/` 附带 Editroom/AppIcon/FFmpeg/OpenH264 许可与源码获取信息，以及
  23 个随包库的许可名清单；其余系统库的上游 copyright 全文完整性、OpenH264 专利条款与最终法律复核仍需发布前确认。
- Linux 运行基线为 Ubuntu 24.04 glibc 2.39（随包 ELF 最高引用 `GLIBC_2.39`、`GLIBCXX_3.4`、`CXXABI_1.3.9`、
  `GCC_4.2.0`）；x86_64 打包与老于该基线 的发行版未验证。Linux release 的 7 条
  `dead_code` 警告记入 `docs/issues/README.md` issue 45。

## 9. 清理与复现

- 本任务独立实例 `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15` 已在初轮与复核修订后各 `colima stop` 一次（最终 rc 0，日志 `colima-stop.log`；随后 `colima status` rc 1「not running」），VM 数据保留在外盘；没有操作其它 colima 实例。所有构建/容器/目标目录都在外盘：colima 5.3G、LINUX_DIR 11G、宿主 target 7.9G，结束时 `/Volumes/DataExt` 818Gi 可用。
- 复现要点：`FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig CARGO_NET_OFFLINE=true CARGO_TARGET_DIR=<外盘>/vm/target CARGO_JOBS=3 scripts/package-linux.sh`（Rust 1.100.0、Ubuntu 24.04 arm64）；干净容器/窗口/图标脚本与原始输出在工作时的 `/Volumes/DataExt/tmp/editroom-release-linux15/` 外部目录，入库副本为 `clean-container/`、`x11/` 与本报告；未把 AppDir、tar.gz 或任何构建产物入库。

## 10. 独立评审复核修订（ACCEPT WITH CHANGES）

代码 `cefb9e3`（合并 main `d440a65` 为 `68c4479`），脚本 `scripts/package-linux.sh`、
`scripts/linux-colima.sh`；`docs/PLATFORM.md`、本报告与 issue 45 同步。

| 项 | 处置与验证 |
| --- | --- |
| P1-1 许可/来源文本 | AppDir `usr/share/licenses/editroom/` 8 文件、tar 前 fail-closed 校验；`licenses/` 保存原文与哈希；FFmpeg/OpenH264 source offer、Editroom/AppIcon license、23 库 THIRD-PARTY notices 已检查。 |
| P2-1 GPL 守卫 | GPL/nonfree CLI 配置、app-linked 前缀配置、libavcodec 内嵌标记与扩展 soname 均拒绝；Ubuntu GPL `/usr/bin/ffmpeg` 负向测试 exit 1。 |
| P2-2 白名单/基线 | `libmvec.so.*` 加入；PLATFORM 记录 Ubuntu 24.04 glibc 2.39、libstdc++/libgcc_s 留系统、x86_64/老 glibc 未验证。 |
| P2-3 strip | 仅暂存副本 `strip --strip-debug`；314,366,120 → 54,743,160 B，log 记录前后字节与 sha；tar 34,272,979 B；所有 verify 在 strip 后运行。 |
| P2-4 CLI RUNPATH | `patchelf` 改 CLI `$ORIGIN/../lib` 与全部 23 库 `$ORIGIN`；第一次只改 FFmpeg 库时发现 `libxcb → libXau/libXdmcp` 直跑失败，改为全部库后干净容器直接 CLI ldd/version/编码全部通过。 |
| P2-5 强制重编码 | 干净容器 `--select 0 --split 1` 强制走 Reencode，stderr 明确 `libopenh264`，输出 1920×1080 2,887,801 B，避免只用 StreamCopy 证明。 |
| P2-6 构建记录 | `linux-colima.sh` 新增 3a 可复现 `/opt/ffmpeg-cli` configure/install/license 文本步骤；`ffmpeg-source-sha256.txt` expected=actual。 |
| P3 | CLI `cp ... || exit 1`；FFmpeg 库名匹配收紧；manifest 与 `usr/lib` 实际集合断言；Linux 7 条 `dead_code` 警告登记 issue 45；Linux 镜像/组件校验与网络绕过见 §3。 |
