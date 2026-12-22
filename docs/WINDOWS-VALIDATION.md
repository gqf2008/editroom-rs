# Windows 自包含包实机验证清单

> **状态：清单草稿，全部未执行（2026-12-22）。** 本路没有 Windows 机器，也没有 `pwsh`；
> `scripts/package-windows.ps1` 只做了文本级静态审阅。本文中的命令、预期结果和复选框都不是实测证据。
> **未实际执行并保存结果的条目，不得标为通过；未跑完整清单前，不得把 `docs/PLATFORM.md` 的 Windows 草稿标为已验证。**

目标：把 zip 复制到一台**没有安装 FFmpeg、Path 中也没有 FFmpeg** 的干净 Windows x64 机器，解压后双击
`Editroom.exe` 即可开窗、显示应用图标，并完成导入、预览和 MP4/WAV 导出；不依赖开发机上的
`FFMPEG_DIR`、MSYS2/vcpkg 环境或系统 FFmpeg。

## 1. 构建机前置条件

- [ ] 原生 Windows x64；不是从 macOS/Linux 交叉编译。
- [ ] Visual Studio Build Tools 2022：MSVC x64 链接器、Windows SDK、Windows 资源编译器可用。
- [ ] Rust `1.100.0` 与 `x86_64-pc-windows-msvc` target；以下命令退出码均为 0：

  ```powershell
  rustc --version
  rustup target list --installed
  cargo --version
  pwsh --version
  ```

- [ ] LLVM/libclang 可供 `ffmpeg-sys-next` 的 bindgen 使用；需要时设置 `LIBCLANG_PATH`。
- [ ] FFmpeg 8.x 是与 MSVC 匹配的 **LGPL-only 共享库构建**，包含对应 CLI、headers 和 import libraries。
  配置应包含 `--disable-gpl --disable-nonfree --enable-libopenh264`，不得包含
  `--enable-gpl` / `--enable-nonfree`。软件 H.264 回退使用 BSD 许可的 OpenH264，不用 GPL 的 x264/x265。
- [ ] FFmpeg 前缀的 `bin\` 中至少有：
  `avcodec-*.dll`、`avformat-*.dll`、`avutil-*.dll`、`swscale-*.dll`、`swresample-*.dll`、
  `avfilter-*.dll`、`avdevice-*.dll`、`ffmpeg.exe`、`ffprobe.exe`。
  脚本会复制该目录的**全部 DLL**，以覆盖 CLI 的 OpenH264 等额外运行期依赖。
- [ ] 把 FFmpeg 源包中的 `LICENSE`（或 `LICENSE.md`）、`COPYING.LGPLv2.1`、`COPYING.LGPLv3`
  放到前缀根目录；脚本也查找 `licenses\`、`share\licenses\ffmpeg\`、`share\doc\ffmpeg\`。
  缺任何一份都会拒绝打包。
- [ ] `FFMPEG_DIR` 或 `-FfmpegDir` 指向此前缀；`ffmpeg-sys-next` 能通过 `FFMPEG_DIR`/pkg-config
  找到 headers 与 import libraries。环境变量在这里只提供路径，不是应用行为开关。

FFmpeg 配置示例（**示意，未在 Windows 执行；在实际 FFmpeg 源码树与所选的 MSVC 构建环境中运行**）：

```text
--toolchain=msvc --target-os=win64 --arch=x86_64 --enable-shared --disable-static \
--disable-gpl --disable-nonfree --enable-libopenh264 --prefix=C:/deps/ffmpeg-lgpl
```

不要直接照抄这个示意代替构建记录；把实际源码版本、源码 tarball SHA256、完整 configure 命令、编译器和
OpenH264 版本写进验证报告。所有随包第三方 DLL 的许可证也要逐项核对，FFmpeg 的三份文本不替代
OpenH264 等其他组件的许可文本。

## 2. 构建与打包

在仓库根目录的原生 Windows 构建机上执行：

```powershell
git rev-parse HEAD
git status --short
pwsh -File scripts/package-windows.ps1 -FfmpegDir C:\deps\ffmpeg-lgpl -Jobs 4
$packageRc = $LASTEXITCODE
```

- [ ] 工作树 commit 已记录；发布产物来自干净提交。
- [ ] `$packageRc -eq 0`。不要用管道后的退出码代替脚本退出码。
- [ ] `crates/editroom-app/build.rs` 的日志没有 `Windows icon not embedded` warning。
  只有**原生 Windows 构建**会通过 `embed-resource` 把 `AppIcon.rc` / `AppIcon.ico` 嵌入 exe。
- [ ] 没有缺 DLL、CLI、许可文件或 GPL/nonfree 守卫错误；这些错误必须使脚本非零退出，不能删掉文件后继续出包。

预期产物（`CARGO_TARGET_DIR` 未设置时在 `target\dist`，否则在该变量指定的目录）：

```text
dist\
  Editroom\
    Editroom.exe
    Editroom.ico
    ffmpeg.exe
    ffprobe.exe
    avcodec-*.dll / avformat-*.dll / avutil-*.dll
    swscale-*.dll / swresample-*.dll / avfilter-*.dll / avdevice-*.dll
    [FFmpeg bin 中的其他非 GPL/nonfree DLL，例如 OpenH264]
    LICENSE
    AppIcon-LICENSE.txt
    FFmpeg-LICENSE.txt
    FFmpeg-COPYING.LGPLv2.1
    FFmpeg-COPYING.LGPLv3
    FFmpeg-NOTICE.txt
    MANIFEST-SHA256.csv
  Editroom-<version>-windows-x64.zip
  Editroom-<version>-windows-x64.zip.sha256
```

- [ ] `FFmpeg-NOTICE.txt` 含实际 CLI 报告的版本与 configuration、官方源码 URL
  （`https://ffmpeg.org/download.html`、`https://git.ffmpeg.org/ffmpeg.git`），没有虚构版权行。
- [ ] `MANIFEST-SHA256.csv` 覆盖 exe、全部 DLL、CLI、图标、许可和 NOTICE 的相对文件名、字节数、SHA256；
  必须含根 `LICENSE`（editroom-rs contributors 的 MIT）与 `AppIcon-LICENSE.txt`
  （Wonder Assembly LLC 的 MIT permission notice），且哈希与源文件一致。
- [ ] zip 包含 `Editroom` 目录中的全部文件（zip 内直接是文件，不再嵌套一层 `Editroom`）。

在构建机验证清单和 zip 哈希：

```powershell
$stage = "C:\path\to\target\dist\Editroom"
$bad = @(
  foreach ($row in (Import-Csv -LiteralPath "$stage\MANIFEST-SHA256.csv")) {
    $file = Join-Path $stage $row.File
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) {
      "missing: $($row.File)"
    } elseif ((Get-Item -LiteralPath $file).Length -ne [int64]$row.Bytes) {
      "size: $($row.File)"
    } elseif ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $row.SHA256) {
      "sha256: $($row.File)"
    }
  }
)
if ($bad.Count -ne 0) { throw ($bad -join "`n") }

$zip = "C:\path\to\target\dist\Editroom-<version>-windows-x64.zip"
Get-FileHash -LiteralPath $zip -Algorithm SHA256
Get-Content -LiteralPath "$zip.sha256"
```

### 2.1 守卫的负向检查

负向测试使用单独的临时 `CARGO_TARGET_DIR`（没有上一轮成功 zip），并确认失败时没有新 zip 或 `.zip.sha256`；
不要让上一轮残留产物伪装成这次结果。

- [ ] 在临时 FFmpeg 前缀副本里移除一个必需 DLL，运行 `-SkipBuild`：脚本非零退出，且不生成“成功”zip；恢复文件。
- [ ] 分别移除 `ffmpeg.exe`、`ffprobe.exe`、一份 LGPL 文本，重复上述检查。
- [ ] 临时把仓库根 `LICENSE` 或 `crates/editroom-app/assets/app-icon/LICENSE-Editroom.txt` 改名，
  运行 `-SkipBuild`：脚本应在 cargo/复制之前非零退出；检查后恢复。
- [ ] 用另一个明确含 `--enable-gpl` 或 `--enable-nonfree` 的 FFmpeg 前缀做负向夹具：脚本在复制前拒绝。
- [ ] 用不含 `--enable-libopenh264` 的 LGPL configuration 做负向夹具：脚本非零退出并明确指出
  Windows H.264 re-encode 需要 libopenh264；不能因 GPL 检查通过而继续。
- [ ] 用 `ffmpeg.exe -version` 非零退出的受控夹具：脚本非零退出，不读取/信任残缺输出。
- [ ] 用退出码 0 但没有任何 `configuration:` 行的受控 CLI 夹具：脚本 fail-closed，非零退出。
- [ ] 在临时前缀副本放入名为 `libx264-test.dll` / `libx265-test.dll` 的负向夹具：脚本按文件名拒绝；
  `libopenh264.dll` 不应触发 x264/x265 守卫。不要用真实 GPL 库生成或分发正式包。
- [ ] 未设置 `-FfmpegDir` / `FFMPEG_DIR` 时脚本非零退出，不再退回“依赖 Path 上的 FFmpeg”。

## 3. 干净 Windows 机器上的包内容与环境

使用新建 VM、系统还原后的测试机或新建本地用户。只复制 zip 与 `.zip.sha256`，不要复制构建机的
`Editroom` 文件夹，以免漏打包文件被同目录残留掩盖。

- [ ] Windows 未安装 FFmpeg；`Get-Command ffmpeg -All -ErrorAction SilentlyContinue` 无结果。
- [ ] `where.exe ffmpeg` / `where.exe ffprobe` 找不到系统命令（非零退出是这里的预期结果）。
- [ ] 当前用户的 `Path` 不含 FFmpeg、MSYS2、vcpkg 的 bin；`FFMPEG_DIR` 未设置。
- [ ] 解压后目录中只有 zip 内的文件，没有上一次验证残留的 DLL：

  ```powershell
  Expand-Archive -LiteralPath .\Editroom-<version>-windows-x64.zip -DestinationPath C:\Editroom-validation -Force
  Set-Location C:\Editroom-validation
  Get-ChildItem -File | Sort-Object Name
  Get-ChildItem -File -Filter *.dll | Sort-Object Name
  Test-Path .\Editroom.exe, .\ffmpeg.exe, .\ffprobe.exe, .\Editroom.ico
  Test-Path .\LICENSE, .\AppIcon-LICENSE.txt, .\FFmpeg-LICENSE.txt
  Test-Path .\FFmpeg-NOTICE.txt, .\FFmpeg-COPYING.LGPLv2.1, .\FFmpeg-COPYING.LGPLv3
  ```

- [ ] 七类 FFmpeg DLL 和两个 CLI 都在；包内没有 `x264`、`x265`、`libx264`、`libx265`、
  `libvmaf`、`libpostproc`、`libfdk-aac` 等 GPL/nonfree DLL。`libopenh264` 是允许的 BSD 许可依赖。
- [ ] 在干净机器按 §2 的相同方法重算 `MANIFEST-SHA256.csv`；无缺失、字节数或哈希不一致。

## 4. 动态依赖检查

在 Visual Studio Developer PowerShell 中使用 `dumpbin`，或使用 Dependencies.exe
（https://github.com/lucasg/Dependencies）查看解析后的绝对路径。记录原始输出，不只写“正常”。

```powershell
dumpbin /dependents .\Editroom.exe | Set-Content -LiteralPath .\dumpbin-Editroom.txt
dumpbin /dependents .\ffmpeg.exe   | Set-Content -LiteralPath .\dumpbin-ffmpeg.txt
dumpbin /dependents .\ffprobe.exe  | Set-Content -LiteralPath .\dumpbin-ffprobe.txt
Get-ChildItem -File -Filter *.dll | ForEach-Object {
  dumpbin /dependents $_.FullName
} | Set-Content -LiteralPath .\dumpbin-DLLs.txt
```

- [ ] `Editroom.exe` 的直接 FFmpeg import 名称都能在包内找到对应 DLL。
- [ ] `ffmpeg.exe`、`ffprobe.exe` 的直接依赖（尤其 `avfilter` / `avdevice` / OpenH264）都能在包内解析。
- [ ] 递归检查所有随包 DLL，未出现 `The system cannot find the file specified`、黄色/红色缺失节点或启动时
  “缺少 xxx.dll”对话框。
- [ ] 用 Dependencies.exe 记录每个非 Windows 系统组件的**实际解析路径**：FFmpeg/OpenH264 等应解析到
  `C:\Editroom-validation`，不是 `C:\ffmpeg`、MSYS2、vcpkg 或其他系统安装目录。
  `dumpbin /dependents` 只列名称，不能单独证明加载路径，二者不能互相替代。
- [ ] Windows 系统 DLL（如 `KERNEL32.dll`、`USER32.dll`）正常解析到系统目录；它们不属于需要随包的 FFmpeg 依赖。

## 5. LGPL/GPL 与包内 CLI

```powershell
$buildconf = @(& .\ffmpeg.exe -hide_banner -buildconf)
$buildconfRc = $LASTEXITCODE
$buildconf | Set-Content -LiteralPath .\ffmpeg-buildconf.txt
if ($buildconfRc -ne 0) { throw "ffmpeg -buildconf exited $buildconfRc" }
$forbidden = @($buildconf | Select-String -Pattern '--enable-gpl|--enable-nonfree')
if ($forbidden.Count -ne 0) { throw ($forbidden -join "`n") }
& .\ffprobe.exe -hide_banner -version
```

- [ ] 上述显式相对路径调用运行的是**包内** CLI，退出码均为 0。
- [ ] 保存的 configuration 不含 `--enable-gpl` / `--enable-nonfree`。
- [ ] configuration 与 `FFmpeg-NOTICE.txt`、构建机记录一致；必须含 `--enable-libopenh264`，
  并核对 OpenH264 许可文本已随包或另行补齐。Windows 没有 VideoToolbox，缺此配置不能通过打包。
- [ ] `AppIcon-LICENSE.txt` 含 Wonder Assembly LLC 的 MIT 版权与 permission notice，内容与
  `crates/editroom-app/assets/app-icon/LICENSE-Editroom.txt` 一致。
- [ ] 许可文件可打开且内容完整，NOTICE 的版本和源码获取说明对应这次包内二进制。

## 6. 双击运行、图标与媒体功能

### 6.1 启动与图标

- [ ] 在资源管理器中双击 `Editroom.exe`（不是从开发终端、不预设任何 FFmpeg 环境）直接打开窗口。
- [ ] 无缺失 DLL、找不到 FFmpeg、找不到设备以外的媒体环境错误；若音频设备不可用，单独记录，不能借此跳过其他项。
- [ ] 资源管理器的 `Editroom.exe` 显示 Editroom 图标。
- [ ] 任务栏运行按钮与 Alt-Tab 显示 Editroom 图标，不是默认 exe 图标。
- [ ] 保存资源管理器、任务栏、Alt-Tab 和完整窗口截图。
- [ ] 松散 `Editroom.ico` 只用于快捷方式/参考；若 exe 图标未显示，不得通过手工给快捷方式换图标把本项判为通过。
  应回到原生构建检查 `build.rs` / `embed-resource` 的资源嵌入日志。

### 6.2 导入与预览

- [ ] 导入一段同时有视频和音频的测试片；片源和预期 codec/时长写入报告。
- [ ] 将片段加入时间线，预览播放至少 30 秒；画面更新、音频可听、拖动定位后仍能播放。
- [ ] 没有回退到系统 FFmpeg 的证据；进程加载模块列表中 FFmpeg/OpenH264 路径仍指向解压目录。

### 6.3 导出 MP4 与 WAV

- [ ] 通过正常 UI 导出 MP4（H.264 + AAC），导出成功且文件非 0 字节。
- [ ] 通过正常 UI 导出 WAV Audio（按 UI 标称的 48 kHz / 24-bit 核对），导出成功且文件非 0 字节。
- [ ] 用**包内** `ffprobe.exe` 检查两个产物并保存 JSON：

  ```powershell
  $mp4Info = @(& .\ffprobe.exe -v error -show_entries stream=codec_name,codec_type,width,height,sample_rate,channels -of json C:\validation-output\out.mp4)
  $mp4ProbeRc = $LASTEXITCODE
  $mp4Info | Set-Content .\ffprobe-out-mp4.json
  $wavInfo = @(& .\ffprobe.exe -v error -show_entries stream=codec_name,codec_type,sample_rate,channels -of json C:\validation-output\out.wav)
  $wavProbeRc = $LASTEXITCODE
  $wavInfo | Set-Content .\ffprobe-out-wav.json
  if ($mp4ProbeRc -ne 0 -or $wavProbeRc -ne 0) { throw "ffprobe failed: mp4=$mp4ProbeRc wav=$wavProbeRc" }
  ```

- [ ] 重新导入 MP4 并可预览；WAV 可播放且时长与原时间线一致（记录允许的一帧/一个采样块级差异，不凭肉眼猜数）。
- [ ] 整个启动→导入→预览→导出过程中没有从网络下载 FFmpeg、没有要求用户安装 FFmpeg。

## 7. 验证结果记录模板

把实际结果保存到 `docs/evidence/p2/<windows-run>/REPORT.md`，原始日志与截图放同目录。
未执行的行保留 `NOT RUN`，失败写 `FAIL`；不得提前复制成 `PASS`。

```text
结论: NOT RUN / PASS / FAIL
机器: [Windows 版本、build、x64、VM/物理机、干净用户/VM 的建立方式]
日期与时区:
仓库 commit:
脚本 commit / diff:
构建机与干净验证机是否不同:
Rust / MSVC / Windows SDK / LLVM / pwsh 版本:
FFmpeg 源码版本、tarball SHA256、完整 configure:
OpenH264 及其他随包第三方组件版本与许可:
zip 文件名、字节数、SHA256:
MANIFEST 复核: NOT RUN / PASS / FAIL
干净机器无 FFmpeg/Path 检查: NOT RUN / PASS / FAIL
包内 DLL/CLI/许可完整性: NOT RUN / PASS / FAIL
dumpbin 原始输出路径:
Dependencies 解析路径截图/导出文件:
ffmpeg -buildconf 原始输出路径:
双击开窗: NOT RUN / PASS / FAIL
资源管理器/任务栏/Alt-Tab 图标截图路径:
导入/30 秒预览: NOT RUN / PASS / FAIL
MP4 导出与 ffprobe JSON 路径: NOT RUN / PASS / FAIL
WAV 导出与 ffprobe JSON 路径: NOT RUN / PASS / FAIL
负向守卫检查: NOT RUN / PASS / FAIL
未通过项（逐项写错误原文、复现步骤、截图/日志）:
未执行项及原因:
```

只有所有必需项都有实机证据、P0/P1 失败已处置后，才能更新 `docs/PLATFORM.md` 的状态矩阵和 §3.3；
静态审阅、交叉编译、在构建机上看到 DLL、仅运行 `ffmpeg -version` 都不能代替干净机器验证。
