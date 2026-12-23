# Changelog

本文件记录 editroom-rs 的显著变更。格式参照
[Keep a Changelog 1.1.0](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循
[Semantic Versioning 2.0.0](https://semver.org/lang/zh-CN/)。本项目首个版本 **0.1.0** 已于 2026-12-22 由 Owner 确认发布（annotated tag `v0.1.0`，
推送到本机 walgit 实例 `origin` 与公开 GitHub 仓库 `gqf2008/editroom-rs`，GitHub Release:
<https://github.com/gqf2008/editroom-rs/releases/tag/v0.1.0>；见
[`docs/RELEASE.md`](docs/RELEASE.md)）。

## [Unreleased]

### Fixed

- 打包与公证脚本及发布文档修复（未改变 v0.1.0 已发布产物）：`notarize-macos.sh` 参数解析（拒绝以 `-`
  开头的选项值、`--selftest` 先校验全部参数再执行、显式凭据文件优先于环境变量 `NOTARY_KEYCHAIN_PROFILE`、
  冲突凭据参数判错）、`--preflight` 要求 Developer ID + hardened runtime 且日志全部经 `redact` 写入、
  `redact` 与 `summary.json` 写入失败立即非零退出、清理复用 `--output-dir` 的旧 summary/日志；
  `package-linux.sh` 拒绝 `--enable-version3` 与禁用编码器配置、强制捆绑并用包内 `ffprobe`/`ffmpeg`（OpenH264）
  验证（去除对宿主 `libx264`/`ffprobe` 的依赖与漏检）、先把绝对化 `CARGO_TARGET_DIR` 规范化并先验证 AppDir
  再产出 tar.gz/AppImage（清理旧归档并对 AppImage 跑 `--appimage-extract-and-run` 导出）、`bundle_libs` 单一
  FFmpeg 前缀 fail-closed 且校验 App/CLI `libavcodec` soname 一致；`linux-colima.sh` 3a 改用功能性复用检查；
  `gen-third-party-notices.py` 固定 UTF-8 解码 `cargo metadata`；修正 `docs/RELEASE.md`/`docs/PLATFORM.md`
  Linux 打包命令（补 `APPIMAGETOOL_SHA256`、`PKG_CONFIG_PATH`、`FFMPEG_CLI_PREFIX`）与过时的「发布前」措辞；
  `package-linux.sh` 固定 `umask 022` 避免调用方 `umask 077` 把随包库/目录以 `0700/0600` 打入 tar/AppImage
  （同用户验证全过、其他用户无法读取）；`linux-colima.sh` Dockerfile rustup 下载改为先落盘再执行（无管道假成功）
  并检查 `rustup toolchain install` 退出码立即失败。
  复核补充：`notarize-macos.sh` 对最终重建 DMG 先在候选路径通过全部检查再替换原 DMG 并写 `DMG-SHA256.txt`
  （失败时保留第一份已装订 DMG 与其哈希文件），并钉死 `/usr/bin/stat`；`package-linux.sh` 的 `ldd` 路径解析
  保留路径中的空格（外置盘挂载点含空格或带空格的 `CARGO_TARGET_DIR`/前缀不再被截断）。

## [0.1.0] - 2026-12-22

> **状态：已发布（Released，2026-12-22，tag `v0.1.0`）**。版本号 `0.1.0`（`Cargo.toml`）；
> macOS arm64 DMG 已 Developer ID 签名并经 Apple 公证/装订，Linux arm64 tar.gz 与 AppImage
> 已自包含打包（含 FFmpeg/OpenH264 与 23 个随包库许可全文）；Windows 打包脚本与实机清单
> 为未实机草稿（本次不提供已验证的 Windows 产物）。未验证项与已知限制如实列在下文与
> [`docs/RELEASE.md`](docs/RELEASE.md)、[`docs/PLATFORM.md`](docs/PLATFORM.md)、issue 47。

### Added

- **编辑器与时间线**：工程模型与 `.room` 读写；剪切/拆分/移动/普通与 ripple/sticky 裁剪/
  分离音频/复制/定格帧/倒放/变速（speed ramp）；链接组、吸附、标记（标尺、标记面板、
  6 色、拖动改时间、重命名）；轨道头 M/S/眼/锁、增益药丸与增益线、淡入淡出手柄、
  加轨/删轨/轨道重命名；59 条命令表（快捷键 + 菜单）、撤销/重做、多标签页（每标签独立
  会话、undo 与播放）、未保存确认、Relink/离线刷新。
- **调色**：Exposure/Contrast/White Balance/Saturation/Temperature/Tint、Shadows/Midtones/
  Highlights 色轮、内置 looks、`.cube` 1D/3D LUT（上限 128³/64 MiB、trilinear）、
  调色复制/粘贴；预览与导出走真实像素渲染。
- **转场、合成与文字**：dissolve / wipe / dipToBlack；叠加层与画中画（transform、18 种
  blend，ProRes 4444 alpha；HEVC alpha 按可用路径处理）；标题/文字片段（字体、字号、颜色、
  位置、跟踪、描边、阴影；`swash` + `unicode-bidi` shaping，Indic/Thai 未验证）；
  ClipEffects（mask/greenScreen/grain/hueSat/levels/dropShadow）；HLG/PQ→Rec.709 tone-map
  与显式 Apple Log/Log2 转换（自动检测与 HDR 工程输出不支持，见已知限制）。
- **音频**：每轨音量/静音/独奏与电平表、镜像波形与 fade 曲线、节拍检测与 cut-to-beat、
  4 段 EQ 5 个预设、BS.1770/R128 响度归一化与导出响度目标、ducking、Audio Scrubbing
  （`app.audioScrubbing` 设置开关）、Voice Isolation 的跨平台降噪替代（明确标为替代品，
  不是 Apple Voice Isolation）；长工程流式分块混音。
- **字幕与转写**：本地 whisper 兼容 CLI（whisper.cpp / ctranslate2 flavor）转写接入、
  字幕轨模型/样式/渲染/隐藏/重置、字幕块编辑 UI（多行文本、字体选择、12 色色板、hex、
  右键菜单、滑杆实时预览）、预览与视频导出、headless `--export` 与 MCP `get_frame`
  绘制字幕。
- **媒体库、搜索与 Magic**：媒体库缩略图/列表布局、文件夹树与面包屑、右键菜单、
  Locate…、Reload Folder from Disk、拖入/选择导入（过滤隐藏文件与包）、书签与文件夹同步；
  格式矩阵（MXF/MKV/WebM/AVI/MOV）与 400 片段压测；内容搜索（可选本地 CLIP 标签器
  87 标签 + 无模型时的关键词/元数据/转写降级并标注）、转写搜索；Magic 计划预览/确认应用
  （一步撤销）、规则规划器、本地/OpenAI 兼容/Anthropic 兼容 provider（BYO key、默认关）。
- **MCP 服务器**：`127.0.0.1` HTTP + stdio 桥，77 个工具定义（覆盖原版 45 个工具并补全
  受限项）；`download_media` 由文件式设置 `mcp.allowDownload` 门控并可重定向/SSRF 校验；
  `analyze_media`/`get_transcript`/`search_media`/`export`/`get_frame` 接通分析、合成导出
  与字幕；`scripts/mcp-smoke.sh` 345 项检查（最新日志 `docs/evidence/p2/wave4-export/mcp-smoke.log`，2026-12-20）。
- **导出**：合成导出（调色/LUT/转场/叠加/文字/字幕/音频混音）；H.264（VideoToolbox、
  无硬件编码器时 libopenh264）与 HEVC（VideoToolbox，从不使用 GPL x265）；MP4/MKV/WebM/MOV
  容器目标；WAV 48 kHz 24-bit；FCPXML（移植原版导出器，未在 Final Cut/Resolve 实机打开）；
  竖屏/方形/自定义 reframe、range 导出、响度目标、取消导出；写临时文件后原子 rename；
  headless CLI 导出与覆盖确认。
- **国际化**：简体中文、繁体中文（台湾用语）、日文、英文四语界面，623 个 key 穷尽翻译；
  `app.language` 文件式设置（默认 `system`，由 `sys-locale` 解析系统语言），Settings 面板
  步进与热加载；CJK 字体回退与排版调整。
- **设置与主题**：`editroom-settings` 文件式设置（29 个键、原子写、热加载、校验、Settings
  面板），行为开关不使用环境变量；五档主题（`dark`/`system`/`grey`/`amber`/`light`）。
- **应用图标与 macOS 生命周期**：采用原版 Editroom AppIcon（MIT，来源与许可见
  `crates/editroom-app/assets/app-icon/`）；macOS 运行时 Dock 图标、X11 窗口图标，
  打包产物含 `.icns`/`.png`/`.ico`；macOS 外部终止（Dock Quit/AppleEvent/注销/关机）
  通过运行时 `applicationShouldTerminate:` 钩子走未保存确认面板。
- **三平台构建、打包与发布准备**：
  - macOS：自建 LGPL-only FFmpeg 8.1.4 + OpenH264 2.7.0、`@rpath` 自包含
    `Editroom.app`/DMG、Developer ID hardened runtime 签名 + Apple 公证/装订（Notarized Developer ID）、随包许可与源码说明。
  - Linux：`package-linux.sh` 自包含 AppDir/tar.gz 与 AppImage（固定 SHA-256 appimagetool），
    完整共享库闭包、GPL 守卫 fail-closed、`$ORIGIN` RUNPATH、9 份许可/来源文件 +
    23 个随包库 copyright 全文/INDEX；在无网络、无系统 FFmpeg 的 `ubuntu:24.04` 容器中验证
    AppRun 导出、包内 OpenH264 重编码与 AppImage `--appimage-extract-and-run`（FUSE 直接运行未验证）。
  - Windows：`package-windows.ps1` 自包含打包草稿（fail-closed 预检、DLL/CLI/许可/
    NOTICE/SHA256 清单）与 `docs/WINDOWS-VALIDATION.md` 实机验证清单（**从未在 Windows 实机运行**）。
  - 发布文档：`docs/RELEASE.md`、`CHANGELOG.md`、`README.md` 安装/运行说明、
    `docs/THIRD-PARTY-RUST.md`（由 `scripts/gen-third-party-notices.py` 生成，覆盖 728 个
    第三方 Rust 依赖的许可与来源声明）。
- **测试、门禁与证据**：`scripts/gates.sh` 10 项门禁（build/test/clippy/fmt、evidence
  构建与 clippy、公开 API 快照、重复实现台账及自测、冒烟）；交互 E2E 脚本（`e2e-p2`、
  `e2e-wave3/4`、`e2e-captions-ui`、`e2e-i18n`）；Wave 15 最终 macOS 干净树门禁 10/10
  exit 0，1493 passed / 0 failed / 10 ignored。

### Known limitations

- **发布范围**：0.1.0 已按 Owner 确认打 annotated tag `v0.1.0` 并推至本机 walgit `origin`；
  Owner 于 2026-12-23 授权后已推送公开 GitHub 仓库 `gqf2008/editroom-rs` 并发布 GitHub Release
  v0.1.0（3 个产物附件，见 `docs/RELEASE.md`、`docs/decisions.md` D-023）；未推其它托管、
  未上应用商店；本次不提供已验证的 Windows 产物。
- **macOS**：已 Developer ID 签名、Apple 公证并装订（`spctl` = Notarized Developer ID）；
  只在同机 arm64 macOS 27.2.1 验证，未在从未安装 Homebrew 的实体 Mac、x86_64 或带
  quarantine 的断网双击上验证；声明最低 macOS 13.0，但只在 27.2.1 上实测；Dock 图标右键
  Quit/注销/关机的字面路径未执行（只验证同一 AppleEvent 的 `NSRunningApplication.terminate()`）；
  最小化/被完全遮挡窗口的外部终止是已知限制（见 `docs/PLATFORM.md` §3.5/§4）。
- **Linux**：仅在 colima Ubuntu 24.04 arm64 容器验证（glibc 2.39 基线）；AppImage 已产出并
  验证 `--appimage-extract-and-run`，FUSE 直接运行、真实桌面双击未验证；x86_64 打包、
  其它发行版、老于 glibc 2.39 的系统、不装 FFmpeg 的实体机、Wayland 真实桌面未验证；
  未重跑 Linux 全量 workspace 测试（上次全量容器门禁 1034 passed / 0 failed，2026-12-19）；
  release 7 条 `dead_code` 警告记入 issue 46（`docs/PLATFORM.md` §3.2/§4）。
- **Windows**：全部未在 Windows 实机验证——构建、测试、`package-windows.ps1` 运行、
  图标资源嵌入、干净机器 DLL 解析、双击开窗与导入/预览/MP4/WAV 导出均待按
  `docs/WINDOWS-VALIDATION.md` 执行；无 MSI/Inno Setup 安装器（`docs/PLATFORM.md` §2/§3.3/§4）。
- **音频与播放**：绝对音频输出延迟的物理校准未做（issue 3）；Audio Scrubbing 与可听
  扬声器路径的耳听验证未做；显示管线固有延迟未计入；可听设备同步测量见 issue 10 与
  `docs/PLATFORM.md` §4。
- **国际化**：四语译文为模型按术语表产出，未经母语者校对（issue 28）；后端自由文本/日志
  仍为英文；Windows CJK 字体回退与运行中切换系统语言未验证（issue 33）。
- **媒体与分析/特效**：HDR 工程输出未实现，HDR/Log 自动检测不支持（需显式设置）；
  MKV/WebM/MOV 导出目标目前只有单测覆盖（主验证与证据为 MP4）；
  Voice Isolation 是跨平台替代品；Magic 的 Apple 本地 provider 仅为 feature-gate 占位，
  真实收费外部服务未调用；FCPXML 未在 Final Cut/Resolve 实机打开；CLIP/whisper 仅按
  现有评估记录，未做全面准确率评估；人脸/美学等原版 Vision 能力未移植
  （`docs/FULL-PARITY.md` §11）。
- **真窗口交互**：多项真窗口鼠标复验使用合成输入（`.cghidEventTap`），未做真人手点
  （issue 32/38/41）；切标签刷新分支、Reload 改名/移动分支、中文输入法路径输入等低优先项
  仍列在 issue 41/43/44。
- **第三方许可**：`docs/THIRD-PARTY-RUST.md` 是依赖元数据清单，不是法律意见；728 个第三方
  Rust 包中 3 个声明 MPL-2.0，`r-efi`（2 个版本）与 `self_cell` 的表达式含可选
  LGPL/GPL 分支，另有 1 个包（`tiny-keccak`）无 `repository` 字段；Rust crate 许可文本随包（当前仅有仓库内清单，未随包打入产物）、
  OpenH264 专利条款与最终法务审核仍未完成（v0.1.0 已发布，列 issue 47 后续跟踪与 `docs/PLATFORM.md` §4）。
