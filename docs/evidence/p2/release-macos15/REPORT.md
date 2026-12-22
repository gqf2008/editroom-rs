# macOS 自包含 LGPL FFmpeg 产品包（release-macos15）

分支 `team/release-macos15`，基点 main `157ba6c`；实现与首轮证据提交 `a2a96fb`，评审修复 `b020e4c`。
目标是让 `Editroom.app` 不再依赖 Homebrew、系统 FFmpeg、pkg-config 或用户 shell 配置。
**本轮没有调用 notarytool、没有 staple、没有上传、没有 push、没有打 tag、没有对外发布。**

## 1. 写前检索与复用结论

| 需求 | 候选既有实现 | 结论 |
| --- | --- | --- |
| FFmpeg CLI 放置位置 | `crates/editroom-export/src/ffmpeg.rs:82-107` 的 `locate_ffmpeg()`；`:182-207` 的 `ffprobe_sibling` / `ffprobe_path` | **复用既有查找顺序**：主程序目录是第一候选，ffprobe 必须位于 ffmpeg 同目录，因此二者放 `Contents/MacOS/`。 |
| LGPL CLI 守卫 | `scripts/package-linux.sh:140-184`：读取 `ffmpeg -version` 的 configuration，空行或 GPL/nonfree fail-closed | **复用策略**，并增加 version3 与任务列出的 GPL/nonfree 编码器选项检查；macOS 单独实现，不执行 Linux `ldd`。 |
| 外盘 target | `scripts/lib/target-dir.sh:25-45` | **原样 source**，app、DMG 和验证输出都落 `$CARGO_TARGET_DIR/dist`。 |
| Linux 依赖收集 | `scripts/package-linux.sh:102-184` 的 `ldd` 闭包 | **不直接复用**：macOS 需要递归 `otool -L`、dylib id、`install_name_tool` 和 `LC_RPATH`。只复用「非系统库收集、未知外部依赖拒绝」的分工。 |
| 图标与 app 骨架 | 旧 `scripts/package-macos.sh`；`docs/evidence/p2/app-icon9/REPORT.md` | **保留** iconutil、Info.plist、DMG staging，签名移到所有资源与依赖就位之后。 |
| FFmpeg/OpenH264 实现 | FFmpeg 官方 8.1.4、Cisco OpenH264 2.7.0 上游源码 | **复用成熟上游**，不写编解码器、不新增 Rust 依赖。 |

重复台账最终 `--check` 无未登记重复；新增的 macOS 脚本与 Linux 脚本职责和平台 API 不同。

## 2. 固定源码与 LGPL 构建

命令（最终脚本完整重跑，exit 0；日志 `ffmpeg-build.log`）：

```bash
scripts/build-ffmpeg-lgpl.sh \
  --prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64 --jobs 3
```

| 项 | 值 |
| --- | --- |
| FFmpeg | 8.1.4，`https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz` |
| FFmpeg tarball SHA-256 | `8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac` |
| OpenH264 | 2.7.0，`https://github.com/cisco/openh264/archive/refs/tags/v2.7.0.tar.gz` |
| OpenH264 tarball SHA-256 | `5178775c8b440073e70920e97d195efff721c0e56d0a78cc82c919e95d54924d` |
| 架构 | macOS arm64 |
| deployment target | **macOS 13.0**（`MACOSX_DEPLOYMENT_TARGET` 与 `-mmacosx-version-min=13.0`） |

摘要来自实际下载文件，`source-archives-sha256.txt` 另做了一次独立 `shasum -a 256`；随后脚本把这些摘要作为预期值固定。
未声称验证了上游 PGP 签名（见「未验证/风险」）。

完整 configure 参数见 `ffmpeg-configure-args.txt`、`ffmpeg-build-info.txt` 和原始 `ffmpeg-buildconf-prefix.txt`。
关键项：

```text
--disable-gpl --disable-nonfree --disable-version3
--enable-shared --disable-static --disable-doc --disable-debug --disable-ffplay
--enable-ffmpeg --enable-ffprobe --disable-autodetect
--enable-libopenh264 --enable-videotoolbox --enable-audiotoolbox
--disable-libx264 --disable-libx265 --disable-libxvid --disable-libvmaf
--disable-libfdk-aac --disable-libopencore-amrnb --disable-libopencore-amrwb
--disable-libvo-amrwbenc --disable-libkvazaar
```

OpenH264、FFmpeg 以及主程序都显式以 macOS 13.0 为最低系统；OpenH264 用环境
`CFLAGS/CXXFLAGS/LDFLAGS=-mmacosx-version-min=13.0`，FFmpeg configure 的 extra cflags/ldflags 也带该参数。
构建脚本安装后逐个断言 `ffmpeg`/`ffprobe`/共享库的 `LC_BUILD_VERSION minos` 等于 13.0；旧版是 26.5，
与 app 的 `LSMinimumSystemVersion=13.0` 失配，本修复消除该问题（见 §9）。

`ffmpeg-license-and-external-libs.txt` 的原始结果：

```text
#define FFMPEG_LICENSE "LGPL version 2.1 or later"
External libraries:
libopenh264
External libraries providing hardware acceleration:
audiotoolbox            videotoolbox
```

`--disable-autodetect` 使 Homebrew 的 x264/x265/xvid/vmaf/fdk-aac 等不会被环境捡入；pkg-config 搜索也限制到该前缀。
OpenH264 是从固定源码构建的共享库（BSD 许可），不是系统/Homebrew 安装。
`ffmpeg-encoders.txt` 含 `libopenh264` 与 `h264_videotoolbox`，没有 libx264/libx265。

前缀阶段 `ffmpeg-otool-prefix.txt` 显示非系统依赖闭包为：7 个 `libav*`/`libsw*` 加 `libopenh264.8.dylib`；
其余只有 Apple system frameworks、`/usr/lib/libSystem.B.dylib`、`/usr/lib/libc++.1.dylib`。
对 `/opt/homebrew`、`/usr/local` 和禁用 GPL/nonfree 库名扫描为 0。
构建机原始 configure/make/install 日志保留在外盘 `…/macos-arm64/build-logs/`，源码和中间树在 `…/build/`。

## 3. 打包改动

`scripts/package-macos.sh` 现在：

1. 必须收到 `--ffmpeg-prefix`（或构建配置回退 `FFMPEG_PREFIX`），不再默认链接 Homebrew；
   以 `FFMPEG_DIR` 和受限 pkg-config 路径编译 release app。
2. 对主程序、ffmpeg、ffprobe 递归读取 `otool -L`，只收集该前缀下的依赖到 `Contents/Frameworks/`；
   其它非 `/usr/lib`、`/System/Library` 的绝对依赖立即失败。实际收集 8 个 dylib：
   avcodec/avdevice/avfilter/avformat/avutil/swresample/swscale 与 OpenH264。
3. 把库 id 与依赖改为 `@rpath/<basename>`；主程序和 CLI 加
   `@executable_path/../Frameworks`，dylib 加 `@loader_path`。
4. 附 `COPYING.LGPLv2.1`、`COPYING.LGPLv3`、FFmpeg `LICENSE.md`、OpenH264 BSD `LICENSE`、
   `FFmpeg-NOTICE.txt`、仓库根 MIT `LICENSE` 和 AppIcon MIT `LICENSE-Editroom.txt`。OpenH264 许可与两个
   MIT 许可都是必需文件；签名前核对完整文件清单，缺文件或空文件立即失败。
5. 所有资源就位后，断言 Info.plist 的 `LSMinimumSystemVersion=13.0`，并逐个检查全部捆绑 Mach-O 的
   minos 精确等于 13.0；有更新或缺失即失败。然后按 dylib → CLI → app 顺序做 Developer ID hardened runtime + secure timestamp 签名。
   若 Developer ID 任一步失败，整个包一致重签 ad-hoc 并标明；不会部分回退。
6. 可用 `--verify-media` 自动做 `env -i` 导出与包内 ffprobe 校验；DMG 后跑 `hdiutil verify`。
   脚本没有 notarytool/staple 路径。

最终 `app-otool-L.txt` 的所有 `libav*` 与 OpenH264 引用均为 `@rpath`，`app-LC_RPATH.txt` 是逐文件
`otool -l | grep -A3 LC_RPATH` 原始输出。对象文件自己的绝对路径仍出现在 `otool` 首行，**不是依赖行**；
依赖行没有 `/opt/homebrew`、`/usr/local` 或 `/Volumes/...` 外部前缀。

一次红→绿：`package-run1-false-positive.log` 中，初版最终扫描把 `otool` 的对象文件首行 `/Volumes/...`
误当成依赖而退出 1。逐依赖白名单检查本来已经通过；修正为不在对象首行上做广义 `/Volumes/` 匹配，
保留逐依赖 fail-closed 后重跑 exit 0。未放宽任何依赖断言。

负向检查：无前缀 exit 2（`package-no-prefix.log`）；指向 Homebrew GPL FFmpeg 的完整假前缀在 cargo 前
exit 1（`package-gpl-guard.log`）。两个脚本均通过 `bash -n` 与 `shellcheck -S warning`。

## 4. 包、签名与 DMG

产物（外盘，不入库二进制）：

```text
/Volumes/DataExt/tmp/cargo-targets/release-macos15-44eef896/dist/Editroom.app
/Volumes/DataExt/tmp/cargo-targets/release-macos15-44eef896/dist/Editroom-0.1.0-macos-arm64.dmg
```

| 检查 | 结果 |
| --- | --- |
| app 体积 | `du -sh` 52 MiB；`du -sk` 53,508 KiB |
| 主程序 | 30,264,496 B；ffmpeg 441,680 B；ffprobe 237,216 B |
| DMG | **25,138,687 B** |
| DMG SHA-256 | `c73c4b10bca3183271871ffaa4bd58d1d38186fe60eb4be4444cae71a5fc210c` |
| `hdiutil verify` | VALID（`dmg-verify.txt`） |
| `codesign --verify --deep --strict --verbose=2` | rc 0，valid on disk / satisfies Designated Requirement |
| hardened runtime / timestamp | `CodeDirectory … flags=0x10000(runtime)`；`Timestamp=Dec 22, 2026 at 19:11:56` |
| `spctl -a -vv` | **rc 3，rejected / Unnotarized Developer ID** |
| deployment target | Info.plist=13.0；11/11 捆绑 Mach-O 的 LC_BUILD_VERSION minos=**13.0**（`app-minos.txt`） |
| MIT / BSD 许可 | `Resources/LICENSE`（e9db8324…df818）、`LICENSE-Editroom.txt`（dd4ed477…b2f9a19）、OpenH264 LICENSE 均在签名前核对并签入 |

`codesign-runtime.txt` 与逐个二进制的 `codesign-nested-runtime.txt` 只保留签名状态，不记录本机身份字符串；`spctl.txt` 的 origin 身份已脱敏。
Developer ID 签名有效不等于公证，本轮没有取得也不声称取得 Gatekeeper 公证通过。

## 5. 隔离环境运行与实际编码

打包命令（签名身份从调用者环境展开，身份字符串不入库）：

```bash
CARGO_JOBS=3 scripts/package-macos.sh \
  --ffmpeg-prefix /Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64 \
  --sign-identity "$MACOS_DEVELOPER_ID_APPLICATION" \
  --verify-media /Volumes/DataExt/GitHub/editroom-rs/.media/clip-a.mp4
```

脚本实际执行的应用验证等价于：

```bash
env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME=<临时目录> TMPDIR=<临时目录> \
  EDITROOM_SETTINGS_PATH=<临时目录>/settings.json \
  Editroom.app/Contents/MacOS/editroom-app \
  --new --import <clip-a.mp4> --append --export <临时目录>/out.mp4
```

结果（`clean-export-*.txt/json`）：

- exit 0；**stdout 0 B**；stderr 只有 export 0% / 100% / exported。
- StreamCopy，0.02 s；包内 ffprobe 可读：H.264 High 1280×720、30 fps、360 帧、12.000 s，AAC 48 kHz 双声道；
  输出 424,162 B。
- 该路径是无修改 remux。probe 的源流标签 `encoder=Lavc… libx264` 来自 `gen-test-media.sh` 生成的输入片源，
  StreamCopy 原样保留元数据；**它不是产品链接的 libx264**。最终 `otool` 与 FFmpeg configure/encoders 均证明包内无 x264。

另用同一个 `env -i` 直接驱动包内 CLI 各编码 1 秒 320×180@30（30 帧）：

| 编码器 | exit | stdout | 输出 | ffprobe |
| --- | ---: | ---: | ---: | --- |
| `libopenh264` | 0 | 0 B | 128,986 B | h264，320×180，30 帧，1.000 s |
| `h264_videotoolbox` | 0 | 0 B | 58,301 B | h264，320×180，30 帧，1.000 s |

原始 stdout/stderr/probe 在 `encode-libopenh264.*`、`encode-h264_videotoolbox.*`。

## 6. 真窗口 GUI

会话已解锁（`IOConsoleUsers` 无 `CGSSessionScreenIsLocked`），没有改锁屏或系统设置。
仍用上述 `env -i`、临时 HOME 启动**包内** app，参数 `--new --import clip-a.mp4 --append`：

- 找到该进程 PID 86773 的 on-screen 窗口 87362，逻辑尺寸 1470×923；`screencapture -x -o -l` 成功。
- app stdout 0 B；stderr 只有 macOS 外部终止钩子安装信息。
- `packaged-window.jpg`（112,271 B，1200 px 宽）可见监视器真实视频帧、媒体缩略图、时间线胶片条和音频波形，
  证明打包后的 libav 解码路径实际工作，不只是 CLI 能打印版本。
- 原始 PNG 505,647 B 留在外盘 `dist/verify-gui/window.png`；入库 JPEG 便于查看。截图后只结束了本任务启动的 app。

## 7. 最终门禁

命令（HEAD `a2a96fb`，临时 `.media` 符号链接指向既有 `gen-test-media.sh` 夹具，跑完删除）：

```bash
CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/release-macos15/gates scripts/gates.sh
```

| 门禁 | exit | 耗时 |
| --- | ---: | ---: |
| build | 0 | 371 s |
| test | 0 | 192 s |
| clippy | 0 | 60 s |
| fmt | 0 | 1 s |
| build-evidence | 0 | 25 s |
| clippy-evidence | 0 | 5 s |
| api-snapshot | 0 | 0 s |
| dup-ledger | 0 | 1 s |
| dup-selftest | 0 | 0 s |
| smoke | 0 | 7 s |

`gates/summary.txt` 结尾为 `summary: build=0 test=0 … smoke=0` 与 **GATES GREEN**。
`gates/test.log` 共 78 个 ok suite，**1493 passed / 0 failed**。
`gates/smoke.log`：`captured 2940x1846 px, 202094 colours` → `SMOKE OK: window rendered a non-blank frame`。
临时 `.media` 符号链接已删除。`gates.sh` 启动时 HEAD 为 `a2a96fb`、uncommitted files 0；
本报告和 `codesign-nested-runtime.txt` 是门禁运行后整理的非代码证据。


## 8. 未验证项与剩余风险

- **未公证、未 staple、未发布**：`spctl` 已明确拒绝为 Unnotarized Developer ID。经过浏览器下载且带 quarantine 的
  产品要无阻碍双击，仍需 Owner 逐次授权的 notarytool/staple 流程；本包只解决运行期依赖自包含。
- 隔离环境是在同一台仍安装 Homebrew 的开发机上做的；`otool` 与 `@rpath` 证明无外部引用，但**没有在一台从未安装
  Homebrew 的实体 Mac 上验证**。所有捆绑代码的 minos 已实测为 13.0，声明的最低系统是 macOS 13.0；
  **没有在 macOS 13 机器上实际启动运行**，仅在本机 macOS 27.2.1 arm64（Darwin 27.2.0）验证。
- 没有 x86_64 包；Linux/Windows 不在本路，也没有改变其打包状态。
- 默认无编辑导出是 StreamCopy；两种编码器由包内 CLI 单独实测。完整合成/调色导出没有在本路另做长片性能或像素基准。
- OpenH264 只提供 H.264 软件兜底；HEVC 无软件兜底，使用 VideoToolbox。H.264/HEVC/AAC 专利许可仍是发布方责任，
  本报告不构成法律意见。全量 Rust 依赖的第三方声明/许可证审计不在本路。
- 源码归档以 HTTPS + 固定 SHA-256 防漂移；没有验证 FFmpeg/OpenH264 上游签名。GitHub 自动生成的 source archive
  依赖其服务保持字节稳定；需要长期镜像时可把已校验 tarball 存入项目批准的制品存储。
- 包内 LGPL 动态库可由兼容构建替换并需重新签名；`FFmpeg-NOTICE.txt` 给出 configure 和对应源码 URL。
  没有捆绑 FFmpeg 源码 tar 本身，提供的是官方对应源码获取方式。


## 9. 评审 ACCEPT WITH CHANGES 的修复

- **P1-1 deployment target**：OpenH264/FFmpeg 加 `MACOSX_DEPLOYMENT_TARGET=13.0` 和编译/链接
  `-mmacosx-version-min=13.0`；Rust 主程序加 `-C link-arg=-mmacosx-version-min=13.0`。构建端和打包端都断言
  每个 Mach-O 的 minos 等于 13.0，打包端还核对 Info.plist 的值。修正前的 `ffmpeg`/库是 26.5、主程序是 11.0；
  修正后的逐文件原始结果见 `ffmpeg-minos-prefix.txt` 与 `app-minos.txt`。
- **P1-2 MIT licenses**：包内新增 `Contents/Resources/LICENSE`（与 main `d440a65` 的仓库根 LICENSE 逐字节相同）
  和 `Contents/Resources/LICENSE-Editroom.txt`；两者存在且非空是签名前的强制条件。
  本分支按“不 merge”约束没有把 main 合入，只引入该许可证原文，来源记于此。
- **P2-1 option parsing**：三个带值参数缺值或空值都在解析处输出错误/用法并 exit 2；新增可复现
  `scripts/package-macos.sh --selftest`。原始负向测试在 `package-option-guards.log`。
- **P2-2 fail-closed files**：关键 mkdir/cp/ln/chmod/rm、Info.plist/PkgInfo 写入、DMG staging 与哈希记录
  都检查失败；OpenH264 许可由可选改为前缀必需，签名前核对完整预期文件清单。缺失 OpenH264 许可的负向测试在
  `package-missing-openh264-license.log`。
