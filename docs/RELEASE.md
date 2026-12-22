# RELEASE — 发版流程与检查清单

本文是 editroom-rs 的发布前流程、产物清单与当前状态记录。
**当前状态（2026-12-22）：版本号仍为 `0.1.0`，尚未公开发布**——没有打 tag、没有上传发布物、
没有对外发布。正式版本号、CHANGELOG、打 tag 与对外发布动作须 **Owner 明确确认**；
macOS 公证（上传 Apple）同样须 Owner 逐次授权。已验证/未验证的平台事实以
[`docs/PLATFORM.md`](PLATFORM.md) 为准，功能清单与已知限制见 [`../CHANGELOG.md`](../CHANGELOG.md)。

## 0. 当前状态一览

| 项目 | 状态 | 证据 / 说明 |
| --- | --- | --- |
| 版本号 | `0.1.0`（`Cargo.toml` `[workspace.package]`；未改动） | 打 tag/发布待 Owner 确认 |
| CHANGELOG | 已写 `0.1.0 - 2026-12-22` 条目并注明「未公开发布」 | [`../CHANGELOG.md`](../CHANGELOG.md) |
| Rust 第三方依赖声明 | 已生成：728 个第三方包（+ 15 个 workspace 成员），`NOASSERTION` 0 | [`THIRD-PARTY-RUST.md`](THIRD-PARTY-RUST.md)，`scripts/gen-third-party-notices.py --check` |
| 干净 main 门禁 | Wave 15 最终 `scripts/gates.sh` 10/10 exit 0；1493 passed / 0 failed / 10 ignored（macOS arm64） | `docs/evidence/p2/release-linux15/`、`docs/REVIEW-P4.md` Wave 15 |
| macOS 包 | 自包含 `.app`/DMG 已在本机构建并验证；Developer ID hardened runtime 签名，**未公证**（`spctl` = Unnotarized Developer ID） | `docs/PLATFORM.md` §3.1；`docs/evidence/p2/release-macos15/REPORT.md` |
| Linux 包 | 自包含 `tar.gz` 在无网络、无系统 FFmpeg 的 `ubuntu:24.04` arm64 容器验证通过；**AppImage 未产出** | `docs/PLATFORM.md` §3.2；`docs/evidence/p2/release-linux15/REPORT.md` |
| Windows 包 | `package-windows.ps1` 与 `WINDOWS-VALIDATION.md` 是草稿；**从未在 Windows 实机执行** | `docs/PLATFORM.md` §3.3；`docs/WINDOWS-VALIDATION.md` |
| 对外发布 | 未执行；需 Owner 确认 | 本文件 §5；`AGENTS.md` §1 授权表 |

## 1. 版本号、CHANGELOG 与发布说明

1. **版本号**：SemVer（`MAJOR.MINOR.PATCH`）。当前是尚未发布的 `0.1.0`；如需升版，由 Owner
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

### 3.1 macOS：自包含 `.app` + DMG（未公证）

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

**公证步骤（另一路推进，通用步骤；当前未执行，须 Owner 逐次授权上传 Apple）**：
在人类已把凭据放进钥匙串 profile 后，对实际 DMG 运行：

```bash
xcrun notarytool submit "$dmg" --keychain-profile "<profile>" --wait
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl -a -vv "$dmg"          # 挂载后对 .app 再核对一次
```

凭据只从钥匙串读取，不写进脚本、命令行或日志；公证完成后重新计算并记录 DMG 的 SHA-256。
发布前还需在**从未安装 Homebrew 的实体 Mac** 与 x86_64/低版本 macOS 上复验（当前未验证）。

### 3.2 Linux：自包含 AppDir + tar.gz（AppImage 待产出）

在 Linux 构建环境（如 `scripts/linux-colima.sh` 的 Ubuntu 24.04 arm64 容器，系统需 FFmpeg
开发库与 GPUI 窗口开发库）中：

```bash
CARGO_JOBS=4 CARGO_TARGET_DIR=$HOME/editroom-linux/target scripts/package-linux.sh
APPIMAGETOOL=/path/to/appimagetool scripts/package-linux.sh   # 有固定版本工具时产出 AppImage
REQUIRE_APPIMAGE=1 scripts/package-linux.sh                   # 无 appimagetool 直接判失败
```

产物（`$CARGO_TARGET_DIR/dist/`）：

- `Editroom-<version>-<arch>.AppDir/`（`AppRun`、`editroom-app.desktop`、图标、
  `usr/bin/editroom-app`、`usr/bin/ffmpeg`、`usr/bin/ffprobe`、`usr/lib/`、`usr/share/licenses/editroom/`）
- `Editroom-<version>-linux-<arch>.tar.gz`
- `Editroom-<version>-<arch>.AppImage`（仅当 `appimagetool` 可用；当前未产出）
- `ldd-<arch>.txt`、`ldd-bundled-<arch>.txt`、`bundled-libraries-<arch>.txt`

验收点：GPL 守卫 fail-closed（CLI/App 两侧 FFmpeg 配置与禁用库名，`--enable-gpl` 前缀必须拒绝）；
`ldd` 无 `not found` 且所有非基础系统库落在 AppDir；`$ORIGIN` RUNPATH 使直接 CLI 不需
`LD_LIBRARY_PATH`；8 份许可/来源文件齐全且非空；在**干净、无网络、无系统 FFmpeg** 的
`ubuntu:24.04` 容器中跑 AppRun 无头导出（stdout 0 B）、强制重编码与包内 ffprobe（步骤见
`docs/evidence/p2/release-linux15/REPORT.md`）；记录 glibc 基线（当前 2.39，arm64）。
AppImage 需固定版本 `appimagetool` 并验证 FUSE 运行；x86_64、其它发行版/旧 glibc、实体机与
Wayland 桌面当前均未验证。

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
- Wave 15 证据中的一次构建参考（不是可复用产物）：macOS DMG 25,138,687 B，SHA-256
  `c73c4b10bca3183271871ffaa4bd58d1d38186fe60eb4be4444cae71a5fc210c`；Linux tar.gz
  34,272,979 B，SHA-256 `f40bfa4e1aa5b8214bf1800fe0ef9350e7998a335e7b09b8cc68757b51ba3084`
  （见 `docs/PLATFORM.md` §3.1/§3.2）。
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
- 该清单是**元数据清单，不是法律意见**：上游 copyright 文本完整性、OpenH264 专利条款、
  Linux 23 个随包库许可全文与最终法务审核仍待发布前完成（issue 47、`docs/PLATFORM.md` §4）。
  不得为了绕开检查删除/放宽 `NOASSERTION` 统计或隐藏告警。

## 5. 打 tag 与对外发布（Owner 确认）

以下动作**先停在这里，未获 Owner 明确授权前不执行**：

1. Owner 确认目标版本号、CHANGELOG 条目与发布说明；
2. 按 §2 在干净 `main` 重跑全部门禁并保存日志（10/10 exit 0）；
3. 三平台产物、哈希、许可文本与实机验证清单齐备，未验证项在发布说明中如实列出；
4. macOS 公证（需 Owner 逐次授权上传 Apple）完成并重新记录哈希（若发布范围包含 macOS）；
5. Owner 确认打 tag 与对外发布方式后，再由 Leader 执行：
   `git tag -a v<version> -m "<release title>"` 与相应推送/发布动作。
   `origin` 目前只有本机 walgit 8081 的 `main` 推送常设授权（`AGENTS.md` §1）；
   **打 tag、推 tag 与其他托管（GitHub/GitLab 等）对外发布均未授权**。
6. 发布后把产物哈希、证据目录与发布说明位置记入 `docs/evidence/` 与 CHANGELOG。

## 6. 发布前检查清单（当前状态，2026-12-22）

- [x] `CHANGELOG.md` 写入 `## [0.1.0] - 2026-12-22`（注明未公开发布）与已知限制
- [x] `docs/RELEASE.md`、`README.md` 安装/运行说明更新
- [x] `docs/THIRD-PARTY-RUST.md` 生成，`scripts/gen-third-party-notices.py --check` rc 0
- [ ] macOS 公证与 stapling（待 Owner 授权与钥匙串凭据；另一路推进）
- [ ] macOS 在从未安装 Homebrew 的实体 Mac / x86_64 / 低版本系统验证
- [ ] Linux AppImage 产出与 FUSE 运行验证（另一路/待固定版本 `appimagetool`）
- [ ] Linux 实体机（无 FFmpeg）/ 其它发行版 / x86_64 / 旧 glibc / Wayland 真实桌面验证
- [ ] Windows 全量实机验证（按 `docs/WINDOWS-VALIDATION.md`，当前从未运行）
- [ ] 三平台第三方许可全文与法务审核（含 OpenH264 专利条款、Linux 23 库全文）
- [ ] `scripts/gates.sh` 在最终干净 `main` 上重跑 10/10 exit 0，并单独执行
  `python3 scripts/gen-third-party-notices.py --check` rc 0
- [ ] Owner 确认版本号 / CHANGELOG / 发布说明，并授权打 tag 与对外发布
