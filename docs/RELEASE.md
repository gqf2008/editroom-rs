# RELEASE — 发版流程与检查清单

本文是 editroom-rs 的发布流程、产物清单与当前状态记录。
**当前状态（2026-12-22/23）：版本 `0.1.0` 已由 Owner 确认发布（annotated tag `v0.1.0`，
推送到本机 walgit `origin`；Owner 于 2026-12-23 授权后推送公开 GitHub 仓库 `gqf2008/editroom-rs`
并发布 GitHub Release <https://github.com/gqf2008/editroom-rs/releases/tag/v0.1.0>，附
macOS DMG、Linux AppImage、Linux tar.gz；其它托管/应用商店未授权未发布）**。macOS arm64 DMG 已 Developer ID
签名并经 Apple 公证/装订；Linux arm64 tar.gz 与 AppImage 已自包含打包并带许可全文；Windows
打包脚本与实机清单仍是未实机草稿（本次不提供已验证的 Windows 产物）。已验证/未验证的平台事实以
[`docs/PLATFORM.md`](PLATFORM.md) 为准，功能清单与已知限制见 [`../CHANGELOG.md`](../CHANGELOG.md)。

## 0. 当前状态一览

| 项目 | 状态 | 证据 / 说明 |
| --- | --- | --- |
| 版本号 | `0.1.0`（`Cargo.toml` `[workspace.package]`） | 已发布 tag `v0.1.0`（Owner 2026-12-22 确认） |
| CHANGELOG | `0.1.0 - 2026-12-22` 已标 Released（tag `v0.1.0`） | [`../CHANGELOG.md`](../CHANGELOG.md) |
| Rust 第三方依赖声明 | 已生成：728 个第三方包（+ 15 个 workspace 成员），`NOASSERTION` 0 | [`THIRD-PARTY-RUST.md`](THIRD-PARTY-RUST.md)，`scripts/gen-third-party-notices.py --check` |
| 干净 main 门禁 | 发布前最终 `scripts/gates.sh` 10/10 exit 0；1493 passed / 0 failed / 10 ignored（macOS arm64） | `docs/evidence/gates/`、`docs/REVIEW-P4.md` Wave 16 |
| macOS 包 | 自包含 `.app`/DMG 25,151,708 B，Developer ID hardened runtime 签名 + **Apple 公证/装订**（`spctl` = Notarized Developer ID） | `docs/PLATFORM.md` §3.1；`docs/evidence/p2/notarize16/REPORT.md` |
| Linux 包 | 自包含 `tar.gz` 34,293,163 B 与 `AppImage` 34,775,424 B，在无网络、无系统 FFmpeg 的 `ubuntu:24.04` arm64 容器验证通过（`--appimage-extract-and-run`；FUSE 直接运行未验证）；含 23 个随包库版权全文 | `docs/PLATFORM.md` §3.2；`docs/evidence/p2/linux-polish16/REPORT.md` |
| Windows 包 | `package-windows.ps1` 与 `WINDOWS-VALIDATION.md` 是草稿；**从未在 Windows 实机执行** | `docs/PLATFORM.md` §3.3；`docs/WINDOWS-VALIDATION.md` |
| 对外发布 | 已按 Owner 确认打 annotated tag `v0.1.0` 并推送本机 walgit `origin`；2026-12-23 Owner 授权后推送公开 GitHub 仓库 `gqf2008/editroom-rs` 并发布 GitHub Release v0.1.0（3 个附件）；其它托管/应用商店未发布（Windows 无已验证产物） | 本文件 §5；`docs/decisions.md` D-023；`AGENTS.md` §1 授权表 |

## 1. 版本号、CHANGELOG 与发布说明

1. **版本号**：SemVer（`MAJOR.MINOR.PATCH`）。当前 `0.1.0` 已发布（后续新版本在 Owner 确认发布前均为未发布状态）；如需升版，由 Owner
   确认后在 `Cargo.toml` 的 `[workspace.package] version` 更新，并同步 `Cargo.lock` 与
   各 `editroom-*` crate 的版本引用（不改变公开 API 契约，除经评审的变更外）。
2. **CHANGELOG**：遵循 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/) 结构；
   每个版本写 `## [x.y.z] - YYYY-MM-DD`，按功能域概括新增/变更/修复/已知限制，不虚构历史版本。
   未发布时条目内必须注明「未公开发布」；已知限制引用 `docs/PLATFORM.md` §4 与对应 issue。
3. **发布说明（release notes）**：由对应 CHANGELOG 节派生，列出产物、平台要求、SHA-256 与
   已知限制；未验证的平台/功能必须如实写明，不得标为「已验证」。

## 2. 发布前门禁（干净 main）

在**干净的 `main`** 上执行并保存日志（退出码是唯一权威，不要接管道）：

```bash
git status --porcelain                 # 必须无输出（干净树）
LOG_DIR=docs/evidence/gates scripts/gates.sh   # 必须 GATES GREEN / 10 项全 exit 0
```

`scripts/gates.sh` 的 10 项（素材缺失时另有按需的 `demo-media` 一条）：`build`、`test`、`clippy`、`fmt`、
`build-evidence`、`clippy-evidence`、`api-snapshot`、`dup-ledger`、`dup-selftest`、`smoke`。
该次运行的 HEAD、未提交文件数与每条退出码写入 `docs/evidence/gates/summary.txt`。

发布前还需确认：

```bash
scripts/api-snapshot.sh --check
python3 scripts/dup-ledger.py --check
python3 scripts/dup-ledger.py --selftest
python3 scripts/gen-third-party-notices.py --check   # 第三方 Rust 依赖清单最新
scripts/package-macos.sh --selftest                   # 打包脚本参数负向自测
```

任何一项非 0 都不进入打包/发布。不同平台的最终验证记录分别放 `docs/evidence/p2/` 下的
`release-macos15/`、`release-linux15/`、`release-windows15/`，新版本发布应各自重新采集。

## 3. 三平台打包

通用要求：构建产物只落外盘 `CARGO_TARGET_DIR`（`scripts/lib/target-dir.sh` 提供），
所有 cargo 命令 `-j` 不超过 8；任何构建/打包日志都不得包含凭据或 Apple 账号信息。
打包脚本本身**不会**打 tag、推送、公证或发布。

### 3.1 macOS：自包含 `.app` + DMG（已公证）

```bash
# 1) 固定版本 LGPL-only FFmpeg 8.1.4 + OpenH264 2.7.0（外盘前缀）
scripts/build-ffmpeg-lgpl.sh --prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64 --jobs 3

# 2) 用同一前缀构建并打包；签名身份由本机钥匙串选择，不入库
CARGO_JOBS=3 scripts/package-macos.sh \
  --ffmpeg-prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64 \
  --sign-identity "$MACOS_DEVELOPER_ID_APPLICATION" \
  --verify-media /absolute/path/to/clip-a.mp4
```

产物与记录（`$CARGO_TARGET_DIR/dist/`）：

- `Editroom.app/`、`Editroom-<version>-macos-<arch>.dmg`、`DMG-SHA256.txt`
- `otool-bundle.txt`、`rpath-bundle.txt`、`minos-bundle.txt`、`ffmpeg-buildconf.txt`、
  `codesign-verify.txt`、`signature-mode.txt`、可选 `verify-clean/`

验收点：`hdiutil verify` VALID；`codesign --verify --deep --strict` rc 0；所有 Mach-O
`minos` 等于 Info.plist 的 `LSMinimumSystemVersion=13.0`；`otool -L` 无 Homebrew/GPL 外部依赖；
`env -i` 隔离导出 stdout 为空且包内 ffprobe 识别；包内有 FFmpeg LGPL/OpenH264 BSD/项目 MIT/
AppIcon 许可与源码说明。`spctl` 在未公证时应如实报告 Unnotarized Developer ID，**不得声称已公证**。

**公证/装订（已完成，2026-12-22，`team/notarize16`）**：用显式调用才上传的 `scripts/notarize-macos.sh`
（凭据从文件读入变量、不打印/不入库，日志脱敏；`--keychain-profile` 为可选非 argv 路线）：

```bash
scripts/notarize-macos.sh --dmg <dmg> --app <app> --identity "Developer ID Application: …" \
  --apple-id-file <file> --team-id-file <file> --password-file <file>
```

流程：签 DMG → 提交 1 → staple DMG 与 app → 用 stapled app 重建签名 DMG → 提交 2 → staple 最终 DMG →
validate/spctl/codesign/hdiutil。结果：两次提交 Accepted（`37c8196e…`、`3b46418d…`）；最终 DMG
25,151,708 B，SHA-256 `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`；
`spctl -t exec Editroom.app` 与 DMG `-t open` 均为 `accepted / Notarized Developer ID`；DMG 拷出 app
隔离导出 rc 0/stdout 0。证据 `docs/evidence/p2/notarize16/`、`docs/decisions.md` D-022。
仍需在**从未安装 Homebrew 的实体 Mac**、x86_64/低版本 macOS 以及带 quarantine 的断网双击上复验（当前未验证）。
公证票据绑定本次构建字节，重建后需重跑脚本。

### 3.2 Linux：自包含 AppDir + tar.gz + AppImage

在 Ubuntu 24.04 / dpkg 构建环境（脚本许可来源映射依赖 `dpkg`/`dpkg-query` 与 `patchelf`，并硬性要求
FFmpeg **8.1.4**、`--enable-libopenh264`、无 `--enable-gpl`/`--enable-nonfree`/`--enable-version3` 的
CLI 前缀；非标准位置前缀需显式传 `FFMPEG_CLI_PREFIX`）中：

```bash
# 通用 dpkg Linux 主机（CARGO_TARGET_DIR 用外盘绝对路径；FFMPEG_CLI_PREFIX 指带 libopenh264 的前缀）：
CARGO_JOBS=4 CARGO_TARGET_DIR=<外盘>/target FFMPEG_CLI_PREFIX=/path/to/ffmpeg-lgpl-cli scripts/package-linux.sh

# 在 scripts/linux-colima.sh 的容器内：链接用 /opt/ffmpeg（无 libopenh264），发布 CLI 前缀为 /opt/ffmpeg-cli；
# 必须同时给 PKG_CONFIG_PATH（容器 ENV 未设，apt 也未装系统 libav*-dev）和外盘挂载路径上的 CARGO_TARGET_DIR：
PKG_CONFIG_PATH=/opt/ffmpeg/lib/pkgconfig FFMPEG_CLI_PREFIX=/opt/ffmpeg-cli \
  CARGO_JOBS=4 CARGO_TARGET_DIR=<外盘 LINUX_DIR>/vm/target scripts/package-linux.sh

APPIMAGETOOL=/path/to/appimagetool APPIMAGETOOL_SHA256=<64位十六进制sha256> scripts/package-linux.sh  # 产出 AppImage（SHA-256 必填）
REQUIRE_APPIMAGE=1 scripts/package-linux.sh                   # 无 appimagetool 直接判失败
```

产物（`$CARGO_TARGET_DIR/dist/`）：

- `Editroom-<version>-<arch>.AppDir/`（`AppRun`、`editroom-app.desktop`、图标、
  `usr/bin/editroom-app`、`usr/bin/ffmpeg`、`usr/bin/ffprobe`、`usr/lib/`、`usr/share/licenses/editroom/`）
- `Editroom-<version>-linux-<arch>.tar.gz`
- `Editroom-<version>-<arch>.AppImage`（当前已产出：34,775,424 B，SHA-256
  `c7d9ce0cfa7d8003a73e656afcfc6f19810536fbdec1d45ad24898c14a1fa0ee`；固定 AppImageKit
  `continuous` asset + 调用方必填的 `APPIMAGETOOL_SHA256`（脚本不内置哈希常量，但指定或找到工具时缺失/不符即 fail-closed）
- `ldd-<arch>.txt`、`ldd-bundled-<arch>.txt`、`bundled-libraries-<arch>.txt`

验收点：GPL/version3 守卫 fail-closed（CLI/App 两侧 FFmpeg 配置与禁用库名，`--enable-gpl`/`--enable-version3` 前缀必须拒绝）；
`ldd` 无 `not found` 且所有非基础系统库落在 AppDir；`$ORIGIN` RUNPATH 使直接 CLI 不需
`LD_LIBRARY_PATH`（AppDir 验证通过后才产出 tar.gz/AppImage；脚本随后对 AppImage 自身跑 `--appimage-extract-and-run` 导出校验）；9 个许可/来源文件 + `third-party/`（23 个随包库 = 15 个 Ubuntu 包 copyright
全文 + 7 个 FFmpeg 源码构建库指向 FFmpeg 文本，`INDEX.txt` 精确覆盖，fail-closed）；在**干净、
无网络、无系统 FFmpeg** 的 `ubuntu:24.04` 容器中跑 AppRun 无头导出（stdout 0 B）、强制重编码
（`libopenh264`）与包内 ffprobe；AppImage 以 `--appimage-extract-and-run`/`APPIMAGE_EXTRACT_AND_RUN=1`
导出 exit 0/stdout 0（验证步骤见 `docs/evidence/p2/linux-polish16/REPORT.md`）；记录 glibc 基线
（当前 2.39，arm64）。**未验证**：AppImage FUSE 直接运行（容器无 `/dev/fuse`）、真实桌面双击、
x86_64、其它发行版/旧 glibc、实体机与 Wayland 桌面。

### 3.3 Windows：自包含 zip（草稿，未实机）

前置条件见 `scripts/package-windows.ps1` 头注与 [`WINDOWS-VALIDATION.md`](WINDOWS-VALIDATION.md)：
原生 Windows x64、Visual Studio Build Tools 2022、Rust `1.100.0` + `x86_64-pc-windows-msvc`、
LLVM/libclang、`pwsh`，以及 LGPL-only FFmpeg 8.x MSVC 共享库前缀（含 headers/import libs、
全部 `bin\` DLL 与 `ffmpeg.exe`/`ffprobe.exe`、许可文本；配置须含 `--enable-libopenh264` 且
不含 `--enable-gpl`/`--enable-nonfree`）。

```powershell
pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -Jobs 4
```

产物（`$env:CARGO_TARGET_DIR\dist` 或 `target\dist`）：

- `Editroom\`（`Editroom.exe`、FFmpeg 全部 DLL、`ffmpeg.exe`/`ffprobe.exe`、`LICENSE`、
  `AppIcon-LICENSE.txt`、FFmpeg 许可、生成的 `FFmpeg-NOTICE.txt`、`Editroom.ico`、
  `MANIFEST-SHA256.csv`）
- `Editroom-<version>-windows-x64.zip`、`Editroom-<version>-windows-x64.zip.sha256`

验收必须按 `docs/WINDOWS-VALIDATION.md` 在**没有安装 FFmpeg 的干净 Windows x64 机器**逐项执行
（构建、负向夹具、DLL 解析、资源管理器/任务栏/Alt-Tab 图标、导入/预览/MP4/WAV 导出、哈希清单），
并保存日志与截图。**当前状态：脚本从未运行，全部条目未执行；未完成实机清单前不得标为已验证。**
当前不提供 MSI/Inno Setup 安装器。

## 4. 产物清单、哈希与许可

| 平台 | 主要产物 | 哈希文件 |
| --- | --- | --- |
| macOS | `Editroom-<version>-macos-<arch>.dmg`、`Editroom.app` | `dist/DMG-SHA256.txt`（`shasum -a 256`） |
| Linux | `Editroom-<version>-linux-<arch>.tar.gz`、`Editroom-<version>-<arch>.AppDir/`、可选 AppImage | 脚本不打印 tar.gz 哈希；发布前用 `sha256sum` 另行生成校验文件 |
| Windows | `Editroom-<version>-windows-x64.zip` | `Editroom-<version>-windows-x64.zip.sha256`、包内 `MANIFEST-SHA256.csv` |

- 每次重新构建都会产生新的哈希；发布前必须对**最终产物**计算 SHA-256（`shasum -a 256` /
  `sha256sum` / `Get-FileHash -Algorithm SHA256`）并写入发布说明与证据目录。
- **0.1.0 发布产物（2026-12-22，外盘 `dist/`，不入库）**：
  - macOS `Editroom-0.1.0-macos-arm64.dmg`：25,151,708 B，SHA-256
    `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`
    （`/Volumes/DataExt/tmp/cargo-targets/notarize16-fddc15bc/dist/`；已签名、公证、装订）
  - Linux `Editroom-0.1.0-aarch64.AppImage`：34,775,424 B，SHA-256
    `c7d9ce0cfa7d8003a73e656afcfc6f19810536fbdec1d45ad24898c14a1fa0ee`；
    `Editroom-0.1.0-linux-aarch64.tar.gz`：34,293,163 B，SHA-256
    `a6f10bd0e524614c0c66b42d3e6b3afd9bb9041051440933bc16f2be6b97acac`
    （`/Volumes/DataExt/tmp/editroom-release-linux15/vm/target/dist/`）
  - Windows：**无已验证产物**（`package-windows.ps1` 从未在 Windows 实机运行；按 `WINDOWS-VALIDATION.md` 待实机）
  - 历史 Wave 15 参考构建（非发布）：macOS DMG 25,138,687 B `c73c4b10…`；Linux tar.gz 34,272,979 B `f40bfa4e…`。
- 产物内必须带：仓库根 `LICENSE`（MIT）、AppIcon 许可、FFmpeg LGPLv2.1/LICENSE/源码说明、
  OpenH264 BSD/源码说明；Linux 另带 23 个随包库的 `THIRD-PARTY-NOTICES.txt`，
  Windows 带 `FFmpeg-NOTICE.txt` 与 `AppIcon-LICENSE.txt`。
- **Rust 第三方依赖声明**：[`docs/THIRD-PARTY-RUST.md`](THIRD-PARTY-RUST.md) 由
  `scripts/gen-third-party-notices.py` 从 `cargo metadata --format-version 1 --locked --offline`
  生成（零外部依赖、离线、无本地路径），列出全部解析包的 name/version/license/license-file/
  repository 与许可分布。当前共 743 个解析包 = 728 个第三方 registry 包 + 15 个 workspace
  成员；缺失 `license` 字段（`NOASSERTION`）0 个；3 个包声明 MPL-2.0，`r-efi`（2 个版本）与
  `self_cell` 的表达式含可选 LGPL/GPL 分支，`tiny-keccak` 无 `repository`。修改依赖或
  `Cargo.lock` 后必须重新生成并提交该文件；版本号变更后同样需要重新生成 `THIRD-PARTY-RUST.md`
  并提交（门禁/发布前执行 `--check`）。`scripts/gates.sh` 目前未包含该 `--check`，需单独执行；
  本分支不修改 `gates.sh`。
- 该清单是**元数据清单，不是法律意见**：上游 copyright 文本完整性、Rust crate 许可文本随包（本清单在仓库内，尚未随包打入二进制产物）、
  OpenH264 专利条款与最终法务审核仍未完成（v0.1.0 已发布，列 issue 47 后续跟踪与 `docs/PLATFORM.md` §4；
  随包共享库的 15 份 Ubuntu copyright 与 7 个 FFmpeg 许可文本映射已按上文随包）。
  不得为了绕开检查删除/放宽 `NOASSERTION` 统计或隐藏告警。

## 5. 打 tag 与对外发布（已执行，Owner 确认）

Owner 于 2026-12-22 指示「打 tag 发版」，据此执行（记录 `docs/decisions.md` D-023）：

1. 版本号 `0.1.0`、CHANGELOG `## [0.1.0] - 2026-12-22` 与发布说明（本文件）经确认；
2. 在干净 `main` 按 §2 重跑全部门禁并保存日志（`docs/evidence/gates/`，10/10 exit 0）；
3. 发布产物与哈希见 §4（macOS 已公证；Linux AppImage + tar.gz + 许可全文）；
4. 执行：`git tag -a v0.1.0 -m "editroom-rs v0.1.0"` 并 `git push origin v0.1.0`
   （`origin` 是本机 walgit 8081 实例）；2026-12-23 Owner 追加授权「推 GitHub 发 release」后，
   创建公开仓库 `gqf2008/editroom-rs`，推送 `main` 与 `v0.1.0`，发布 GitHub Release
   <https://github.com/gqf2008/editroom-rs/releases/tag/v0.1.0>（附件：`Editroom-0.1.0-macos-arm64.dmg`
   25,151,708 B、`Editroom-0.1.0-aarch64.AppImage` 34,775,424 B、`Editroom-0.1.0-linux-aarch64.tar.gz`
   34,293,163 B；Windows 无附件）；其它托管/应用商店未发布；
5. 发布说明即 `CHANGELOG.md` 0.1.0 节与本文件；未验证项（Windows 实机、无 Homebrew 实体
   Mac/其它架构/旧系统、Linux FUSE 直接运行/实体机/Wayland、OpenH264 专利与最终法务审核）
   在 CHANGELOG、PLATFORM §4 与 issue 47 如实保留；
6. 未上传任何应用商店/公开分发站点；未提供 Windows 已验证产物。

## 6. 发布前检查清单（状态，2026-12-22 发布后）

- [x] `CHANGELOG.md` `## [0.1.0] - 2026-12-22` 标 Released（tag `v0.1.0`）与已知限制
- [x] `docs/RELEASE.md`、`README.md` 安装/运行说明更新（macOS 已公证、Linux AppImage 已产出）
- [x] `docs/THIRD-PARTY-RUST.md` 生成，`scripts/gen-third-party-notices.py --check` rc 0
- [x] macOS 公证与 stapling（`team/notarize16`，两次 Accepted，`spctl` Notarized Developer ID）
- [ ] macOS 在从未安装 Homebrew 的实体 Mac / x86_64 / 低版本系统 / quarantine 断网双击验证
- [x] Linux AppImage 产出（SHA 锁定的 appimagetool）与干净容器 `--appimage-extract-and-run` 验证
- [ ] Linux AppImage FUSE 直接运行 / 真实桌面双击
- [ ] Linux 实体机（无 FFmpeg）/ 其它发行版 / x86_64 / 旧 glibc / Wayland 真实桌面验证
- [ ] Windows 全量实机验证（按 `docs/WINDOWS-VALIDATION.md`，当前从未运行；本次无 Windows 产物）
- [x] 三平台第三方许可文本打包（macOS 随包；Linux 9 文件 + 23 库 copyright/INDEX；Windows 脚本已就绪）
- [ ] OpenH264 专利条款与最终法务审核
- [x] `scripts/gates.sh` 在最终干净 `main` 上重跑 10/10 exit 0，并单独执行
  `python3 scripts/gen-third-party-notices.py --check` rc 0
- [x] Owner 确认版本号 / CHANGELOG / 发布说明，并授权打 tag（`v0.1.0` 推至本机 walgit `origin`）
  与 GitHub Release（公开仓库 `gqf2008/editroom-rs`，3 个附件已上传，2026-12-23；其它托管/商店未发布）
