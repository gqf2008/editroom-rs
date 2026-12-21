# 应用图标（AppIcon）

分支 `team/app-icon9`（基点 `main` `c3ab77e`；代码提交 `7cc6cba`、`a565392`、`69b7c56`、`f85702d`、`4a47c4c`、
`ebbb4d0`、`da344e6`，复审 P2 修订 `f328ddd`、`af15298`、`5f2f0c1`、`4614a24`）。任务：给 editroom-rs 加上应用图标，覆盖所有能显示图标的入口——仓库内图标资产、macOS `.app`
（`AppIcon.icns` + `CFBundleIconFile`）、macOS 非 bundle 运行时的 Dock 图标、X11 窗口图标、Linux 打包图标、
Windows `.ico` 与 exe 嵌入（未实机），以及相应文档。

## 1. 写前检索与复用结论

| 需求 | 候选既有实现（file:line） | 结论 |
| --- | --- | --- |
| GPUI 窗口图标 | `gpui-0.3.0/src/platform.rs:2965-2967`：`WindowOptions.icon: Option<Arc<image::RgbaImage>>`，注释 "An image to set as the window icon (x11 only)"，字段带 `#[cfg_attr(feature = "wayland", allow(dead_code))]` | **复用**：开窗处 `icon: app_icon::window_icon()`（内嵌 256 px PNG；`image` 已是 app 依赖并启用 `png`）。X11 生效；Wayland/macOS 忽略（按 GPUI 源码）。 |
| macOS Dock 运行时图标 | 无既有实现。`crates/editroom-app/src/main.rs:11` 是 `#![forbid(unsafe_code)]`；`crates/editroom-app/src/theme.rs:451` 是 app 里 `cfg(target_os = "macos")` 的写法先例 | **新建** `crates/editroom-platform`：仅 macOS 依赖 `objc2 = "=0.6.5"`、`objc2-app-kit = "=0.3.2"`（特性 `NSApplication`、`NSImage`、`NSResponder`）、`objc2-foundation = "=0.3.2"`（特性 `NSData`、`NSObject`），封装 `NSImage::initWithData` + `NSApplication::sharedApplication(mtm)` + `setApplicationIconImage`（`objc2-app-kit-0.3.2/src/generated/NSApplication.rs:488,735-737`、`NSImage.rs:194`）。**不复用 app crate 内联的理由**：`setApplicationIconImage` 是 `unsafe` Objective-C 调用，放进 app 就要去掉或局部放开 `forbid(unsafe_code)`，丢掉整个 50+ 文件壳层的 unsafe 保证。非 macOS 为 no-op（返回 `false`）。 |
| 依赖版本 | `Cargo.lock` 已有 `objc2 0.6.5`（:3848）、`objc2-app-kit 0.3.2`（:3873）、`objc2-foundation 0.3.2`（:4029）——由 `gpui_platform_macos 0.3.0`、`cpal 0.18.2`、`editroom-media` 引入；`embed-resource 3.0.12`（:1621）由 `gpui 0.3.0` 在 Windows 上的 build-dep 引入 | **复用已锁精确版本**（`=` 固定），无新包下载、无版本变更；`Cargo.lock` 只新增 `editroom-platform` 条目与 `editroom-app` 的两个依赖引用。许可：objc2 系列 MIT / Apache-2.0；embed-resource MIT。 |
| app 内线图标 | `crates/editroom-app/src/icons.rs:1-14`（`LineIcon` 移植，窗口内 UI 线图标） | **不复用**：是窗口内的线条 UI 图标，不是应用图标（AppIcon），两者无关。 |
| macOS 打包 | `scripts/package-macos.sh`（头注原文 "No app icon is bundled yet"；`Info.plist` 无 `CFBundleIconFile`；`Contents/Resources` 为空） | **扩展**：脚本内从 `AppIcon.appiconset` 组装 `AppIcon.iconset`，`iconutil -c icns` 生成 `Contents/Resources/AppIcon.icns`（可复现），`Info.plist` 加 `CFBundleIconFile=AppIcon`，在 `codesign` 之前完成；头注同步。 |
| Linux 打包占位图 | `scripts/package-linux.sh` 中 python3 标准库画 256×256 渐变的 heredoc | **替换**：拷贝 `icon_256x256@1x.png` 到 AppDir 根 `editroom-app.png` 与 `usr/share/icons/hicolor/256x256/apps/editroom-app.png`；`.desktop` 的 `Icon=editroom-app` 不变；头注同步。 |
| Windows 打包 | `scripts/package-windows.ps1`（草稿、从未运行；无图标） | **扩展**：把 `AppIcon.ico` 拷到 `Editroom.exe` 旁；`build.rs` 在原生 Windows 构建上以 `embed-resource` 嵌入 exe。**未实机验证**。 |
| 图标素材 | 原版 `/Volumes/DataExt/GitHub/Editroom/Editroom/Assets.xcassets/AppIcon.appiconset/`（MIT） | **逐字节拷贝**到 `crates/editroom-app/assets/app-icon/AppIcon.appiconset/`（10 PNG + `Contents.json`；`diff -r` 与 `LICENSE` 对比一致），另附 `LICENSE-Editroom.txt`（原版 MIT 全文，Copyright (c) 2026 Wonder Assembly LLC）与 `README.md`（来源/归属/各入口用法）。原版未改动。 |

## 2. 改动摘要

- **资产** `crates/editroom-app/assets/app-icon/`：`AppIcon.appiconset/`（16–1024 px 全套 + `Contents.json`）、
  `README.md`、`LICENSE-Editroom.txt`、派生的 `icon_48x48.png`（`sips -z 48 48` 自 256 px，Windows 48 px）、
  `AppIcon.ico`（16/32/48/64/128/256，PNG 压缩条目，108,116 B）由 `scripts/gen-app-icon-ico.py` 生成
  （零依赖、离线、确定性，`--check` 校验入库文件）、`AppIcon.rc`（`1 ICON "AppIcon.ico"`）。
- **新 crate** `crates/editroom-platform`（workspace member + workspace 依赖 + app 依赖）：`png_size`（纯 Rust PNG
  IHDR 尺寸解析，3 个单测）与 `set_macos_dock_icon_png`（macOS `NSImage::initWithData` +
  `NSApplication::sharedApplication(mtm)` + `setApplicationIconImage`；主线程凭 `MainThreadMarker`；其他平台 no-op）。
- **`crates/editroom-app`**：新模块 `src/app_icon.rs`（内嵌 512 px 与 256 px PNG；`install_dock_icon()` 在
  `cx.activate(true)` 后调用，失败写 stderr；`window_icon()` 解码 256 px；2 个单测校验 PNG 尺寸和解码）；
  `src/main.rs` 只加 `mod app_icon;`、一行 `app_icon::install_dock_icon();` 与 `WindowOptions` 的
  `icon: app_icon::window_icon(),`。`#![forbid(unsafe_code)]` 保留。
- **`crates/editroom-app/build.rs`**：仅 `cfg!(windows)` 且 `CARGO_CFG_TARGET_OS=windows` 时用 `embed-resource`
  编译 `AppIcon.rc`（`ParamsIncludeDirs(["assets/app-icon"])`）；非 Windows 空操作。`embed-resource = "=3.0.12"` 只在
  `[target.'cfg(target_os = "windows")'.build-dependencies]`。
- **打包脚本**：`scripts/package-macos.sh`（icns + `CFBundleIconFile`）、`scripts/package-linux.sh`（真实 256 px
  图标两处安装，去掉 python 占位图）、`scripts/package-windows.ps1`（附 `Editroom.ico`，头注注明 exe 嵌入未实机）。
- **文档**：`docs/PLATFORM.md` §3.1/§3.2/§3.3 打包说明、新增 §3.4「应用图标（AppIcon）」、§4 未验证项；`README.md`
  workspace 表加 `editroom-platform`、许可证小节写明图标来源与许可。
- **API 快照**：`docs/api/PUBLIC-API.md` 重新生成（`editroom-platform` 两个 pub fn，`editroom-app` 的
  `install_dock_icon`/`window_icon`）。

## 3. 验证

### 3.1 门禁（`docs/evidence/p2/app-icon9/gates/`）

复审修订后的最终一轮：`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/app-icon9/gates scripts/gates.sh`（HEAD `4614a24`，
uncommitted 0；临时 `.media` 符号链接跑完已删除），`gates/summary.txt`：

```text
build            exit=0   11s  cargo build --workspace -j 3
test             exit=0  182s  cargo test --workspace -j 3
clippy           exit=0    6s  cargo clippy --workspace --all-targets -j 3 -- -D warnings
fmt              exit=0    4s  cargo fmt --all -- --check
build-evidence   exit=0   16s  cargo build -p editroom-app --features evidence -j 3
clippy-evidence  exit=0    2s  cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings
api-snapshot     exit=0    0s  scripts/api-snapshot.sh --check
dup-ledger       exit=0    2s  python3 scripts/dup-ledger.py --check
dup-selftest     exit=0    0s  python3 scripts/dup-ledger.py --selftest
smoke            exit=0   16s  scripts/smoke.sh
GATES GREEN
```

第一轮（HEAD `ebbb4d0`）同为 10/10 exit=0（build 291s / test 281s / clippy 105s）。两轮 `test.log` 都是 72 个
`test result: ok`，合计 **1362 passed / 0 failed**（含新测试 `editroom-platform` 的 `reads_png_dimensions`、
`rejects_non_png_and_zero_sizes`、`rejects_invalid_bytes_deterministically`，以及
`editroom_app::app_icon::tests::embedded_dock_icon_is_512_png`、`embedded_window_icon_is_256_png`）。

单独的早期红→绿：新代码首次编译时 `editroom-platform` 因 `NSApplication` 在 objc2-app-kit 0.3.2 里被
`NSResponder` 特性 gate 而报 `E0432: no NSApplication in the root`；补 `NSResponder` 特性后
`cargo check -p editroom-platform` 通过（7s）。`cargo test -p editroom-platform -p editroom-app -j 3`：
267 + 3 passed（app 267 含新增 2，platform 3）。

### 3.2 macOS 打包实跑（`macos-package.log`、`macos-package-verify.log`）

`CARGO_JOBS=3 scripts/package-macos.sh`（worktree 外盘 target `app-icon9-ced6a30c`），exit 0：

- release 构建 6m21s；`Editroom.app` 30M；DMG `Editroom-0.1.0-macos-arm64.dmg` **12,756,861 字节**，
  sha256 `c4afe4cc7546decdf7f728d19736f67969d6676be77c36eaafec975da9a78d0c`；`hdiutil verify` VALID。
- `Contents/Resources/AppIcon.icns` 存在（1,121,853 字节），是脚本内 `iconutil -c icns` 从 iconset 生成的。
- `plutil -p Contents/Info.plist` → `"CFBundleIconFile" => "AppIcon"`；`plutil -lint` OK。
- `codesign --verify --deep --strict --verbose=2` → `valid on disk` / `satisfies its Designated Requirement`（rc 0）。
- `iconutil -c iconset` 反解 icns 回 10 张 PNG，`sips` 尺寸：16, 32, 32, 64, 128, 256, 256, 512, 512, 1024
  （对应 16x16@1x/@2x … 512x512@1x/@2x）。

### 3.3 macOS 运行时 Dock 图标（`runtime-dock.log`、`dock-icon.png`、`dock-with-app.png`）

- 锁屏状态：`ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -` 无 `CGSSessionScreenIsLocked`
  → **未锁屏**。
- 用 worktree 的 debug 二进制（`debug/editroom-app`，无参数 = 真实编辑器空工程，`EDITROOM_SETTINGS_PATH` 指向临时目录）
  启动：`CGWindowListCopyWindowInfo` 看到 on-screen 窗口 `owner=editroom-app name=editroom-rs`（window 75939）；
  `lsappinfo` 显示 `"editroom-app"`、pid 63259、`type="Foreground"`（非 bundle，`bundleID NULL`）。app 的 stderr
  0 字节（`install_dock_icon()` 成功时静默、失败才打 stderr）。
- Dock 证据：本会话 Dock 设置 `autohide=1`（隐藏），合成鼠标事件没有唤出 Dock，于是临时
  `defaults write com.apple.dock autohide -bool false` + `killall Dock` 截图，截图后立刻恢复为 `true` + `killall Dock`
  并确认 `defaults read com.apple.dock autohide` → `1`。第一次启动（在 Dock 重启之前 check in）在截图里没有 tile；
  在 Dock 运行时重新启动 app 后 `screencapture -x -o -l <Dock window>` 拍到橙色胶片+马的 AppIcon tile（带运行小圆点），
  裁切图 `dock-icon.png`（220×180）、整张 `dock-with-app.png`（2940×1912）。随后已结束 app 进程。
- `NSRunningApplication(processIdentifier:).icon` 对非 bundle 进程返回 LaunchServices 的通用 `exec` 图标，不反映
  `setApplicationIconImage`，所以不能用它作证据（记录在 `runtime-dock.log`）。
- 复审后 `install_dock_icon()` 移到 `cx.activate(true)` 之前（`af15298`），重新构建 debug 二进制并重复上述
  截图流程（HEAD `af15298`，window 76276，app stderr 0 字节，autohide 恢复为 1）：Dock 仍显示 AppIcon tile
  （`dock-icon.png` / `dock-with-app.png` 已替换为这一轮；`runtime-dock.log` 末尾有记录）。

## 4. 未验证项 / 剩余风险

- **Linux 打包未重跑**：`scripts/package-linux.sh` 的图标改动（去掉 python 占位图、安装 256 px PNG 与 hicolor 路径）
  只做了 `bash -n` 语法检查，没有在 colima 容器里重跑打包；X11 的 `WindowOptions.icon` 也没有在 Linux 窗口里截图核对
  （代码路径只经过 macOS 编译与单测）。
- **Wayland**：GPUI 0.3.0 的 `WindowOptions.icon` 只被 X11 读取（字段注释与 Wayland 分支 `allow(dead_code)`），
  Wayland 下窗口图标被忽略，按设计无操作。
- **Windows 未实机**：`AppIcon.ico` 的结构用 python 重新解析校验（6 个条目、PNG 载荷尺寸 16/32/48/64/128/256，
  `scripts/gen-app-icon-ico.py --check` 通过），但 `package-windows.ps1` 未运行；`build.rs` 的 `embed-resource`
  exe 嵌入没有在 Windows 上构建/运行过（macOS 构建不编译它，`cargo clippy --workspace --all-targets` 已覆盖本机配置）。
- **Linux 包里的图标**：256 px 对 512@2x 的 Retina 场景只有一张 PNG（hicolor 只放了 256x256）；需要更多尺寸可再扩。
- **macOS 打包产物**：DMG 仍是 ad-hoc 签名（与既有结论一致），未做 Developer ID/公证；`otool` 仍链接构建机 Homebrew
  FFmpeg（既有未解决项，不属本任务）。
- 为了拍 Dock 图，临时改过本机 Dock 的 `autohide`（已恢复为原值 `1`）并重启过 Dock（两轮共四次）。
- `app_icon::window_icon()` 在 macOS 上也会解码内嵌的 256 px PNG（`WindowOptions.icon` 在 macOS 被 GPUI 忽略）；
  复审指出这是可选项，保留现状：每次启动只解码一次，统一代码路径也让解码单测在 macOS 上有意义。

## 5. 复审 P2 修订（团队负责人 review: ACCEPT，无 P0/P1）

1. **`scripts/gen-app-icon-ico.py` 可执行位**：`f328ddd` 把 mode 从 100644 改为 100755（README/PLATFORM 里直接
   调用 `scripts/gen-app-icon-ico.py --check`）。
2. **Windows 交叉编译不嵌入图标**：`5f2f0c1` 在 `build.rs` 头注说明 `cfg!(windows)` 是宿主平台，从
   macOS/Linux `--target x86_64-pc-windows-msvc` 交叉编译不会嵌入图标；`docs/PLATFORM.md` §3.3 同步。
3. **Dock 图标设置时机**：`af15298` 把 `app_icon::install_dock_icon()` 移到 `cx.activate(true)` 之前（避免 Dock 先闪
   通用图标）；`NSApplication` 在 GPUI 调 run 闭包时已存在，调用安全。重新构建 debug 二进制并做了上图的 Dock
   截图复核；`test`/`clippy`/`fmt`/`evidence` 门禁全 0，app stderr 0 字节。
4. **Windows 包注释**：`5f2f0c1` 改正 `package-windows.ps1` 的注释——放在 exe 旁的松散 `.ico` 不会改变
   `Editroom.exe` 自身的 Explorer/任务栏图标（只供快捷方式/“更改图标”或作参考），exe 图标只来自原生构建的
   `build.rs` 嵌入资源；PLATFORM §3.3 同步。
5. **`window_icon()` 在 macOS 上多余解码**：可选，保留（理由见 §4 末条）。
