# Linux 发布前剩余两项：AppImage 产出与随包库许可全文（linux-polish16，未发布）

> 分支 `team/linux-polish16`（基点 main `0290d3b`）；只改 `scripts/package-linux.sh`、文档与证据，**不改 Rust/产品行为**，不 push、不合并、不打 tag、不对外发布。AppDir、tar.gz、AppImage、colima VM 与构建产物都在外盘
> `/Volumes/DataExt/tmp/editroom-release-linux15/`，**未入库**。容器沿用上一轮的独立 `colima` 实例
> `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15`（未干扰其它 colima 实例，结束时停止）。

## 1. 范围、复用与写前检索

- **复用** `scripts/package-linux.sh` 既有 AppImage 分支（`APPIMAGETOOL`/`REQUIRE_APPIMAGE`，`ARCH=<arch> appimagetool <AppDir> <AppImage>`）与许可 payload
  （`usr/share/licenses/editroom/` 8 文件 + `THIRD-PARTY-NOTICES.txt`）、`scripts/linux-colima.sh` 的 Ubuntu 24.04 arm64
  构建容器（`editroom-linux`，Rust 1.100.0、`/opt/ffmpeg`、`/opt/ffmpeg-cli`、`patchelf`、`xvfb-run`/`import`/`xwininfo`），以及
  `docs/evidence/p2/release-linux15/verify-clean-container.sh` 的干净无网络容器 11 步验证。没有新增自研解析器：第三方映射直接用宿主机
  `dpkg -S`/`dpkg-query -W` 与 `/usr/share/doc/<pkg>/copyright`。
- 候选既有实现：`scripts/package-linux.sh:775-797`（旧 AppImage 调用，无 SHA/ELF/大小/半成品处理）、
  `scripts/package-linux.sh:548-611`（旧 `THIRD-PARTY-NOTICES.txt` 只列许可名）、`docs/evidence/p2/release-linux15/appimagetool-availability.txt`
  （容器无 appimagetool、apt 无候选）。本轮在既有分支上增强，不重写脚本。
- 容器侧唯一变更：为 `appimagetool` 调用系统 `file(1)` 而在 builder 容器补装 Ubuntu `file` 5.45 包（日志
  `apt-file-polish16.log`；干净验证容器不安装任何东西）。

## 2. AppImage：固定 SHA-256 的 appimagetool 与产出

### 2.1 工具选择（含固定 tag 的实测缺陷）

| 候选 | 结果 |
| --- | --- |
| AppImageKit 最后一个固定 tag **release 12**（2019-05-01），asset `appimagetool-aarch64.AppImage`，6,263,984 B，sha256 `c9d058310a4e04b9fbbd81340fff2b5fb44943a630b31881e321719f271bd41a`（SHA-1 `0161f6d1d2212c9d5333e13da5f2ed4502c3ab8e` 与 release 的 `.zsync` 头一致） | 能生成 AppImage（34,776,240 B，sha256 `9ba4390d…eb3af`），但其内嵌 runtime 的 `DT_NEEDED` 含**未版本化 `libz.so`**；在干净 `ubuntu:24.04`（只有 `libz.so.1`，无 `zlib1g-dev`）启动即报 `error while loading shared libraries: libz.so`，退出 127。**弃用**，证据 `release12-package-linux.log`、`release12-runtime-libz-failure.log`。 |
| AppImageKit `continuous` release asset（2023-03-08），`https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-aarch64.AppImage`，6,115,712 B，sha256 `a48972e5ae91c944c5a7c80214e7e0a42dd6aa3ae979d8756203512a74ff574d`（SHA-1 `17d08c58364207033e1874ea9c0023041d720162` 与同 release `.zsync` 头一致；自报 `appimagetool, continuous build (commit 5735cc5), build <local dev build> built on 2023-03-08 22:51:59 UTC`） | runtime `DT_NEEDED` 为 `libdl.so.2 libpthread.so.0 libz.so.1 libc.so.6 ld-linux-aarch64.so.1`（干净 Ubuntu 24.04 具备）；`--appimage-extract-and-run` / `APPIMAGE_EXTRACT_AND_RUN=1` 均可用且不污染 stdout（0 B）。**采用**。 |

`continuous` 是移动 tag，不能像固定 tag 那样按名字钉死：脚本要求调用者必须传 `APPIMAGETOOL_SHA256`（未设置/非 64 位十六进制/不符均 fail-closed，绝不运行未校验工具），
并始终打印工具路径与 sha256；`docs/PLATFORM.md` §3.2 与脚本头注写死 URL/SHA-256/自报版本。下载只走 GitHub 发布 asset
（经 GitHub API asset endpoint 的 ranged 请求分段取回，因本网络直连 GitHub 发布下载约 3–4 KB/s 且多次停滞；取回后大小与
`.zsync` 的 SHA-1 逐字节核对，并记录 sha256）。没有使用 curl|sh、未固定镜像或第三方镜像。

### 2.2 脚本行为（`scripts/package-linux.sh`）

- `APPIMAGETOOL` 指定（或 PATH 找到）但不可执行 → 失败；`APPIMAGETOOL_SHA256` **必需**（未设置、非 64 位十六进制、
  或与工具实际 sha256 不符 → 失败）；打印 `appimagetool <path> (sha256 …)`。
- 工具成功后若输出为空、非 ELF、大小读取为空/非数值/不在 [1 MiB, 2×AppDir]、或 AppImage sha256 为空/非 64 位十六进制
  → 删除半成品并失败（修复空值绕过算术比较的漏洞）。
- `ARCH=<uname -m> <tool> <AppDir> <Editroom-<ver>-<arch>.AppImage>`；工具非 0 退出、未产出文件、非 ELF（魔数
  `7f 45 4c 46`）、或大小不合理（< 1 MiB 或 > 2×AppDir 体积）→ **删除半成品并失败**；成功后打印并记录大小与 sha256。
- 未提供 `APPIMAGETOOL` 时保持旧行为：只出 AppDir + tar.gz，打印固定工具的获取/校验/运行命令，`REQUIRE_APPIMAGE=1` 才失败。
- 容器无 FUSE 时用 `APPIMAGE_EXTRACT_AND_RUN=1` 运行 appimagetool 本身（不改变产品行为；属于构建脚本调用环境）。
- 新增 verify 断言：打包后检查 `usr/share/licenses/editroom/third-party/INDEX.txt` 存在、精确覆盖 manifest 的 23 个
  soname、每行引用的版权文件存在且非空（`package-linux: verify: third-party/INDEX.txt covers 23 bundled libraries; copyright files present`）。

### 2.3 最终产物与干净容器验证

- **AppImage**：`Editroom-0.1.0-aarch64.AppImage`，**34,775,424 字节**，sha256
  `c7d9ce0cfa7d8003a73e656afcfc6f19810536fbdec1d45ad24898c14a1fa0ee`，ELF 魔数 `7f 45 4c 46`，位于外盘
  `/Volumes/DataExt/tmp/editroom-release-linux15/vm/target/dist/`（未入库）。
- 打包脚本 verify：`ldd editroom-app/ffmpeg/ffprobe` 无缺失且全部非基础库在 AppDir；直接 `ldd usr/bin/ffmpeg`/`ffprobe`
  无 `LD_LIBRARY_PATH` 自包含；AppRun 无头导出 exit 0（h264 320×180、2.0 s、65,197 B）；Xvfb 窗口非空白
  （`X root grab YMAX=227`）。
- **干净无网络 `ubuntu:24.04`**（`--network none`，`system-absence` 确认 `no-system-ffmpeg`/`no-system-ffprobe`/
  `no-system-openh264`/`no-dev-fuse`/`no-fusermount`；`verify-appimage-clean.sh`，rc 0）：
  - `/work/Editroom.AppImage --appimage-extract-and-run --new --import clip.mp4 --append --export out-flag.mp4` → **exit 0、
    stdout 0 B**；ffprobe（AppImage 解包内自带）h264 320×180、duration 2.0 s、size 65,197 B。
  - `APPIMAGE_EXTRACT_AND_RUN=1 /work/Editroom.AppImage --new … --export out-env.mp4` → **exit 0、stdout 0 B**；同样
    h264 320×180、2.0 s、65,197 B。
  - `--appimage-extract` 解包后直接运行 `squashfs-root/AppRun --new … --export out-extracted.mp4` → exit 0、
    **stdout 0 B**；同样 h264 320×180、2.0 s、65,197 B。
  - 解包内许可：`third-party/INDEX.txt` 存在（23 行）、`third-party/*/copyright` 15 个、8 个既有许可/来源文件齐全
    （`INDEX_OK`、`REQUIRED_LICENSE_FILES_OK`）。
  - **FUSE 直接运行**：`/work/Editroom.AppImage --new …` → exit 1（`dlopen(): error loading libfuse.so.2` / AppImages require
    FUSE），因为干净容器没有 `/dev/fuse` 也没有 `libfuse.so.2`。**FUSE 直接运行仍属未验证**（只验证了 extract-and-run 两条路径
    与解包 AppRun；真机/带 FUSE 容器未跑）。
- 证据：`package-linux.log`、`package-linux.rc`（0）、`package-inspect.log`、`clean-container-appimage/`、
  `clean-container-appimage-run.log`、`verify-appimage-clean.sh`、`appimagetool-pinned.txt`、
  `appimagetool-continuous-aarch64.AppImage.zsync`。

## 3. 第三方随包库许可全文

- 对 `bundled-libraries-aarch64.txt` 里 `usr/lib` 实际随包的 **23 个**库逐行处理（`readlink -f` 后的真实路径→`dpkg -S`
  找唯一 Ubuntu 包→`dpkg-query -W` 取 `${Version}` 与 `${source:Package} ${source:Version}`→复制
  `/usr/share/doc/<pkg>/copyright`，缺失时回退 `LICENSE`/`LICENSE.txt`/`LICENSE.md`/`copyright.gz` 到
  `usr/share/licenses/editroom/third-party/<pkg>/copyright`）。
- 结果：**15 个 Ubuntu 包**（16 个 dpkg 系统库；`libbrotli1` 同时提供 `libbrotlidec.so.1` 与 `libbrotlicommon.so.1`）
  + **7 个 FFmpeg 运行时库**（`libavutil/libavformat/libswscale/libswresample/libavcodec/libavdevice/libavfilter`，来自钉死
  LGPL 源码构建的 `/opt/ffmpeg-cli/lib`，不是 dpkg 包）在 `third-party/INDEX.txt` 指向
  `FFmpeg-LICENSE; FFmpeg-COPYING.LGPLv2.1; FFmpeg-SOURCE-OFFER.txt`。
- `third-party/INDEX.txt`（5,535 B，sha256 `b20b8e38…d07434`）：注释头 + 每库一行 TSV：
  `SONAME<TAB>PACKAGE<TAB>VERSION<TAB>COPYRIGHT FILE(S)<TAB>BUNDLED SOURCE`，dpkg 行末列记录真实路径、源包及版权文件
  sha256。完整清单：

| 随包库（soname） | 包 / 版本 | 版权文件 |
| --- | --- | --- |
| libxcb.so.1 | libxcb1 1.15-1ubuntu2（源 libxcb） | third-party/libxcb1/copyright |
| libxcb-xkb.so.1 | libxcb-xkb1 1.15-1ubuntu2（源 libxcb） | third-party/libxcb-xkb1/copyright |
| libfreetype.so.6 | libfreetype6 2.13.2+dfsg-1ubuntu0.2 | third-party/libfreetype6/copyright |
| libxkbcommon.so.0 | libxkbcommon0 1.6.0-1build1 | third-party/libxkbcommon0/copyright |
| libxkbcommon-x11.so.0 | libxkbcommon-x11-0 1.6.0-1build1 | third-party/libxkbcommon-x11-0/copyright |
| libasound.so.2 | libasound2t64 1.2.11-1ubuntu0.6 | third-party/libasound2t64/copyright |
| libXau.so.6 | libxau6 1:1.0.9-1build6 | third-party/libxau6/copyright |
| libXdmcp.so.6 | libxdmcp6 1:1.1.3-0ubuntu6 | third-party/libxdmcp6/copyright |
| libz.so.1 | zlib1g 1:1.3.dfsg-3.1ubuntu2.3 | third-party/zlib1g/copyright |
| libbz2.so.1.0 | libbz2-1.0 1.0.8-5.1ubuntu0.1 | third-party/libbz2-1.0/copyright |
| libpng16.so.16 | libpng16-16t64 1.6.43-5ubuntu0.7 | third-party/libpng16-16t64/copyright |
| libbrotlidec.so.1、libbrotlicommon.so.1 | libbrotli1 1.1.0-2ubuntu0.1 | third-party/libbrotli1/copyright |
| libbsd.so.0 | libbsd0 0.12.1-1build1.1 | third-party/libbsd0/copyright |
| libmd.so.0 | libmd0 1.1.0-2build1.1 | third-party/libmd0/copyright |
| libopenh264.so.7 | libopenh264-7 2.4.1+dfsg-1 | third-party/libopenh264-7/copyright（与 OpenH264-COPYING 同字节） |
| 7 个 FFmpeg 运行时库 | FFmpeg (editroom LGPL build) 8.1.4 | FFmpeg-LICENSE; FFmpeg-COPYING.LGPLv2.1; FFmpeg-SOURCE-OFFER.txt |

- **缺口：无**。23 个库全部获得失败关闭的映射；没有编造文本。Ubuntu 的 `copyright` 文件是各包上游许可声明与全文
  （Debian copyright 格式）；`libopenh264-7` 的 copyright 同时已作为 `OpenH264-COPYING` 保留；既有的
  `Editroom-LICENSE`、`AppIcon-LICENSE.txt`、`FFmpeg-LICENSE`、`FFmpeg-COPYING.LGPLv2.1`、`FFmpeg-SOURCE-OFFER.txt`、
  `OpenH264-COPYING`、`OpenH264-SOURCE-OFFER.txt`、`THIRD-PARTY-NOTICES.txt` 全部保留且 fail-closed 必填。
- fail-closed 行为：缺 `dpkg`/`dpkg-query`、随包库来源缺失、dpkg 归属不是恰好 1 个包、包无版本、找不到非空
  copyright/changelog 文件，或 verify 发现 INDEX 与 manifest 不一致/引用文件缺失 → 脚本在 tar 之前失败。
- 证据：`licenses/`（9 个顶层文件 + `third-party/` 15 个版权原文与 INDEX.txt，逐文件 sha256 见 `package-inspect.log`）。

## 4. 重新打包后的 tar.gz 与干净容器验证

- `Editroom-0.1.0-linux-aarch64.tar.gz`：**34,293,163 字节**，sha256
  `a6f10bd0e524614c0c66b42d3e6b3afd9bb9041051440933bc16f2be6b97acac`（上一轮 34,272,979 B，增加约 20 KB 版权文本）。
  tar 81 条，其中 `usr/share/licenses/editroom/` 42 条（`tar-entries.txt`、`tar-license-entries.txt`）。
- AppDir 88M；`usr/lib` 23 个库与 manifest 完全一致；`editroom-app` 暂存副本 `strip --strip-debug`：
  314,366,152 → **54,743,192 B**（sha256 `c5b9adf7…27216` → `35bf33b0…c56ae`）；打包与 verify 全部通过。
- 干净无网络 `ubuntu:24.04` 容器（无系统 ffmpeg/ffprobe/OpenH264）对最终 AppDir 重跑 11 步：**rc 全 0**
  （`clean-container/rc.txt`）：直接 CLI `-version`/`-c:v libopenh264`、AppRun 无头导出 h264 320×180 2.0 s 65,197 B
  stdout 0 B、`--select 0 --split 1` 强制重编码 `Reencode { video_encoder: "libopenh264" }` 输出 h264 1920×1080 2.0 s
  2,887,801 B、包内 buildconf 仅 LGPL/OpenH264。

## 5. 门禁（macOS 宿主，Rust 未改）

- 命令：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -j 3 -- -D warnings`、
  `cargo test --workspace -j 3`、evidence build/clippy（`cargo build -p editroom-app --features evidence -j 3`、
  `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings`）、`scripts/api-snapshot.sh --check`、
  `python3 scripts/dup-ledger.py --check`、`python3 scripts/dup-ledger.py --selftest`、
  `CARGO_JOBS=3 scripts/smoke.sh`；临时 `.media` 符号链接用完删除。日志 `gates/`。
- 结果：`gates/summary.txt` **10/10 exit 0 · GATES GREEN**（build 0、test 0、clippy 0、fmt 0、build-evidence 0、
  clippy-evidence 0、api-snapshot 0、dup-ledger 0、dup-selftest 0、smoke 0）；`gates/test.log` **78 suites / 1493 passed /
  0 failed**；`gates/smoke.log` `SMOKE OK: window rendered a non-blank frame`；逐项日志 `gates/*.log`。干净树复跑：HEAD `375bf2e`、uncommitted files 0、10/10 exit 0、GATES GREEN（build 0s / test 76s / clippy 1s / fmt 1s /
  build-evidence 0s / clippy-evidence 1s / api-snapshot 0s / dup-ledger 0s / dup-selftest 1s / smoke 4s）；
  `scripts/package-linux.sh` 只改脚本，`bash -n` 通过；临时 `.media` 符号链接已删除。

## 6. 未验证 / 风险

- **AppImage 的 FUSE 直接运行**未验证（干净容器无 `/dev/fuse` 与 `libfuse.so.2`）；只验证了 `--appimage-extract-and-run`、
  `APPIMAGE_EXTRACT_AND_RUN=1` 和人工解包后的 AppRun（均 exit 0、stdout 0 B、导出 h264 320×180 2.0 s 65,197 B）。
  真实桌面双击、带 FUSE 的真机/容器待补。
- AppImage runtime（2023-03-08）自身依赖 `libz.so.1`（干净 Ubuntu 24.04 自带；无 zlib 的极简系统/其它发行版未验证）。
- appimagetool 来自 `continuous` 移动 tag，以记录的 SHA-256 固定校验，不是不可变固定 tag（release 12 的固定 tag 因
  runtime 链接未版本化 `libz.so` 不可用，见 §2.1；其复现命令、退出码 127 与 `libz.so` stderr 记在
  `release12-runtime-libz-failure.log`，重打包日志 `review-fixes/release12-repackage.log`）；若 upstream 重新上传该 asset，`APPIMAGETOOL_SHA256` 会使其明确失败而不是静默换工具。
- 真实不装 FFmpeg 的 Linux 实体机、其它发行版/架构、x86_64 打包、老于 glibc 2.39 的系统、Wayland 与真实桌面未验证；
  Linux 全量 workspace 测试本轮未在容器重跑（Rust 源未改；macOS 门禁见 `gates/`）；Linux release 的 7 条 `dead_code`
  警告（issue 46）未改，仍保留。
- 许可合规：已随包 15 个 Ubuntu 包 copyright 原文 + 7 个 FFmpeg 源码构建库映射 + 既有许可/来源文件；OpenH264 专利条款、
  全量 Rust 依赖声明与最终法务审核仍属发布前事项。Ubuntu `copyright` 是打包来源的原文，不是法务结论。
- `linux-colima.sh` 未改；已有容器 `editroom-linux`（VM 数据保留在外盘）在本轮只补装 `file`；结束时
  `COLIMA_HOME=/Volumes/DataExt/tmp/colima-editroom-release15 colima stop` rc 0，随后 `colima status` rc 1
  「colima is not running」（`colima-stop.log`、`colima-status-after-stop.log`），未操作其它 colima 实例。
- 宿主上原本有一个指向不存在目录的 `~/Library/Caches/colima` 损坏符号链接（`colima start` 报 `mkdir ... file exists`）；
  本轮按该链接目标只在外盘创建了 `/Volumes/DataExt/tmp/colima/_cache/colima` 目录使其可解析，未改符号链接本身。

## 7. 评审复核修订（ACCEPT WITH CHANGES，2026-12-22）

评审基 HEAD `14bbb0a`（无 P0/P1，5 个 P2）；本路在 `team/linux-polish16` 内合入 main `c74a961`
（`notarize16` + `release-docs16`，合并提交解决 `docs/PLATFORM.md` §4 与 `docs/issues/README.md` 第 47 行冲突，保留 macOS
已公证/文档完成 + Linux AppImage/许可全文完成），并完成以下修订：

| 项 | 处置与验证 |
| --- | --- |
| P2-1 状态矩阵矛盾 | `docs/PLATFORM.md` §0 的 Linux 行改为 `linux-polish16`：新 tar **34,293,163 B** / sha256 `a6f10bd0…97acac`、AppImage **34,775,424 B** / sha256 `c7d9ce0c…a1fa0ee`（ELF 校验、固定 SHA-256 appimagetool）、9 个许可/来源文件 + `third-party/` 15 包 copyright 全文与 `INDEX.txt`（23 行）、AppImage 已产出且 FUSE 直接运行未验证、证据 `docs/evidence/p2/linux-polish16/`。 |
| P2-2 SHA-256 可选 | `scripts/package-linux.sh`：只要 `APPIMAGETOOL` 指定或 PATH 找到工具，`APPIMAGETOOL_SHA256` 即为**必需**（未设置、非 64 位十六进制、不匹配均 exit 1，工具不运行）；头注/PLATFORM/REPORT 措辞同步。假工具负向测试 11 例全 PASS（`review-fixes/fake-tool-tests.txt`、`review-fixes/fake-tool/T*.log`、驱动 `review-fixes/run-fake-tool-tests.sh`）：未设置、不匹配、非十六进制、过短、不可执行、非 ELF、过小、工具退出 3（半成品删除）、无输出。 |
| P2-3 空值/非数值绕过 | 新增 `case` 守卫：空/非数值 AppImage size、空/非数值 AppDir `du` 结果、空/非十六进制/非 64 位 AppImage sha256 都 `rm -f` 半成品并 exit 1；用 PATH shim（`review-fixes/fake-tool/shim-stat`、`shim-sha256sum`）分别触发 T10/T11 PASS。 |
| P2-4 退出码与失败日志 | `verify-clean-container.sh`/`verify-appimage-clean.sh` 现在写入 `<out>/verify.rc`，并 `chmod +x`；重跑后 `verify-clean-container.rc`=0、`verify-appimage-clean.rc`=0（`clean-container/verify.rc`、`clean-container-appimage/verify.rc` 同为 0，`rc.txt` 11 步 / 6 步全 0）。`release12-runtime-libz-failure.log` 重建为命令 + 退出码（三条路径均 exit 127、stdout 0 B、stderr `libz.so`），重打包日志 `review-fixes/release12-repackage.log`（release12 AppImage 34,776,240 B，仅用于失败复现；最终产物已从 `saved-dist` 原样恢复，sha/size 不变，见 `review-fixes/artifacts-unchanged.txt`）。 |
| P2-5 SC2034 | verify 循环改为 `read -r idx_soname _ _ idx_files _`；`shellcheck -S warning scripts/package-linux.sh` 与两个 verify 脚本 rc 0（`review-fixes/shellcheck.log`）。 |
| 合并与检查 | 合并 main `c74a961`；合并后因只改 shell 守卫/文档（无 Rust 变化）未重跑全量容器打包与完整 gates；补跑 `bash -n`、`shellcheck`、`cargo fmt --all -- --check`、`scripts/api-snapshot.sh --check`、`dup-ledger.py --check`/`--selftest` 全 rc 0（`review-fixes/*.log`）。先前干净树全量门禁（HEAD 375bf2e，10/10 exit 0、78 suites 1493 passed）保留在 `gates/`；最终产物 tar/AppImage 保持原 sha 与大小，未重新生成。 |

**colima stop 日志里的 `cd:` 行**：首次 `colima stop` 从宿主 cwd `/Volumes/DataExt/GitHub/editroom-rs` 调用时出现
`bash: line 1: cd: /Volumes/DataExt/GitHub/editroom-rs: No such file or directory`：colima 在 guest 侧沿用了宿主
cwd，而该 VM 只挂载了任务外盘目录、没有仓库根路径。从 guest 可见路径 `/Volumes/DataExt/tmp` 重跑 `colima stop`（rc 0）
后该行消失（`colima-stop.log` 中 `cd:` 计数 0），确认无害；结束时 `colima status` rc 1「colima is not running」。
