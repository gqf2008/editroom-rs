# Windows 自包含打包准备（release-windows15）

分支 `team/release-windows15`，基点 `main` `157ba6c`。日期：2026-12-22。

提交：

- `d674e0e` `fix: fail closed on incomplete Windows FFmpeg packages`
- `7e39a3c` `docs: add Windows self-contained validation checklist`
- `9b6218a` `fix: complete Windows package license and encoder guards`
- 本报告与复审文档同步提交为分支后续 docs 提交；最终 HEAD 以 `git log -1` 为准。

> **结论：只完成脚本、LICENSE 与文档的文本级静态审阅/修改。没有 Windows 机器，本机也没有 `pwsh`；
> 没有在 Windows 上构建、链接、运行、打包或验证，没有生成 Windows exe/zip。**
> `scripts/package-windows.ps1` 仍是未运行草稿；`docs/WINDOWS-VALIDATION.md` 中所有实机项均未执行。

## 1. 范围与复用结论

- 扩展既有 `scripts/package-windows.ps1`，没有另建打包器；保留 `FfmpegDir`、`Jobs`、`SkipBuild`、target 路径和 zip 命名。
- 复用 `scripts/package-linux.sh` 的 LGPL CLI configuration fail-closed 规则及“CLI 还需要 avfilter/avdevice”的既有结论；
  不复用 Bash 实现，因为 PowerShell 路径、数组和原生命令退出码不同。
- 沿用 `crates/editroom-export/src/ffmpeg.rs:82` 的 CLI 查找契约：`ffmpeg.exe`/`ffprobe.exe` 放在 `Editroom.exe` 旁，PATH 只是兜底。
- 沿用 `crates/editroom-app/build.rs:15-38` 的原生 Windows `embed-resource` 图标资源；本路没有修改 Rust/Cargo。
- 按 `docs/ARCHITECTURE.md:552-558` 落实 FFmpeg LGPL 文本、GPL/nonfree 禁令与源码获取说明。
- 复审后新增仓库根 `LICENSE`，与 `Cargo.toml` 的 `license = "MIT"`、`authors = ["editroom-rs contributors"]` 一致；
  原版 AppIcon 的 Wonder Assembly LLC MIT 文本仍独立保留并随包，不混入根版权行。

没有新增近似实现，重复台账无需新增条目。

## 2. 初审发现与修复

| 原问题 | 修复 |
| --- | --- |
| `FFMPEG_DIR` 为空只警告，仍可产出依赖系统 FFmpeg 的 zip | 强制 `-FfmpegDir`/`FFMPEG_DIR`，缺失即 throw。 |
| 只枚举五类 DLL，缺失静默；avfilter/avdevice/OpenH264 等 CLI 依赖无保证 | 强制七类 DLL；复制 FFmpeg `bin\` 全部 DLL；staged 再断言七类均存在。 |
| 缺 ffmpeg/ffprobe 只警告；GPL 或 configuration 不可读时删 CLI 后继续出包 | 两个 CLI 都必须存在、退出码 0、含 configuration；GPL/nonfree/不可读均 fail closed，不进入复制/zip。 |
| DLL 没有 GPL 文件名检查 | 增加 x264/x265、libvmaf、libpostproc、libfdk-aac 等黑名单；锚定名称，不误伤 libopenh264。 |
| FFmpeg 许可文本可选，没有源码获取说明 | 三份许可强制；生成含真实版本/configuration 与官方源码 URL 的 `FFmpeg-NOTICE.txt`，不虚构版权行。 |
| workspace version 未匹配时先取 `.Matches[0]` | 先判断 `Select-String` 结果是否 `$null`，再读取 capture。 |
| 没有 staged 完整性和逐文件校验清单 | 强制 staged 文件断言；生成 `MANIFEST-SHA256.csv`（每个 payload 的字节数/SHA256）与 zip `.sha256`。 |
| 仓库 LICENSE、图标等输入在 cargo 后才发现，且原仓库根 LICENSE 实际不存在 | 新增根 MIT `LICENSE`；根许可、`AppIcon.ico`、AppIcon 许可全部移到 cargo 前预检。 |
| 包内没有原版 AppIcon 的 MIT 许可 | 复制为 `AppIcon-LICENSE.txt`，加入 staged 必需文件、manifest 和验证清单。 |
| 只拒绝 GPL/nonfree，没有强制声明的 OpenH264 前置条件 | ffmpeg configuration 必须含独立 token `--enable-libopenh264`；缺失时明确报错 Windows 无 VideoToolbox、H.264 re-encode 需要 libopenh264。 |

## 3. 静态审阅核对点

以下是文本审阅与静态断言，**不是 PowerShell parser 或运行结果**：

- `Set-StrictMode -Version Latest`；`Jobs < 1` 拒绝；数组均用 `@(...)` 固定，避免单元素展开影响 `.Count`。
- 路径读取/复制/删除使用 `-LiteralPath`；通配符只用于 DLL `-Filter`/`-like`；删除目标固定为 `targetDir\dist` 下的 stage/zip。
- ffmpeg、ffprobe、cargo 都在调用后保存并检查自身退出码；没有 cargo 管道。
- 根 LICENSE、AppIcon 资产及许可、FFmpeg DLL/CLI/许可均在 cargo 前检查；release exe 只能在 build/SkipBuild 输入后检查。
- OpenH264 检查位于 GPL 检查后、许可与 build 前；configuration 缺失、CLI 非零、无 OpenH264 都有独立拒绝路径。
- `AppIcon-LICENSE.txt`、三份 FFmpeg 许可、根 LICENSE、NOTICE 都进入 staged 必需文件列表；manifest 枚举所有 payload，自然覆盖这些文件。
- NOTICE 的版本/configuration 来自实际 CLI 输出变量；没有硬编码版本、版权持有人或实测结论。
- manifest 不包含自身以避免自哈希；zip 在 manifest 后生成，包含 manifest；zip 哈希单独保存。
- 轻量静态断言检查了 MIT 文本、AppIcon 版权行、OpenH264 guard、检查顺序以及忽略注释/引号后的 `()`/`[]`/`{}` 配对。
  这不能证明 PowerShell 语义、参数绑定或 cmdlet 兼容性。

## 4. 文档

- `docs/WINDOWS-VALIDATION.md`：原生构建前置条件、包内容与 manifest、负向守卫、无 FFmpeg 干净机器、
  dumpbin + Dependencies、buildconf、图标、导入/预览、MP4/WAV 导出及结果模板。
- 负向清单包含：缺 DLL/CLI/LGPL/根或图标许可、GPL/nonfree、无 OpenH264、CLI 非零退出、退出 0 但无 configuration、
  x264/x265 文件名，以及未设置 FfmpegDir。
- `docs/PLATFORM.md` 状态矩阵、§3.3、§4 与上述行为一致；没有提升 Windows 验证状态，报告链接指向本文件。

## 5. 本机实际执行的检查

初审后和 `9b6218a` 复审修复后均执行；以下使用 worktree 绝对路径，退出码为命令自身（未经管道）：

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo fmt --all --manifest-path .../Cargo.toml -- --check` | 0 | 通过；本路未改 Rust。 |
| `.../scripts/api-snapshot.sh --check` | 0 | `public API snapshot is up to date`。 |
| `python3 .../scripts/dup-ledger.py --check` | 0 | 无未登记重复，1 条台账有效。 |
| `python3 .../scripts/dup-ledger.py --selftest` | 0 | 负向夹具按预期检出，`selftest ok`。 |
| `git -C ... diff --check` | 0 | 无 whitespace error。 |
| Python `-I` 静态断言 | 0 | 初审检查必需 guard/payload、GPL 正则和分隔符；复审另检查 MIT/AppIcon 文本、OpenH264 guard 和 cargo 前检查顺序，均通过。 |
| `command -v pwsh` 探测 | 未找到 | `pwsh: NOT INSTALLED`；未安装新系统工具，未运行 PowerShell parser/script。 |

本路只有 `.ps1`、LICENSE 与 Markdown，没有 Rust/Cargo 变更，因此**没有运行** `cargo build`、`cargo test`、clippy、
`scripts/smoke.sh` 或完整 `scripts/gates.sh`；也没有运行 `bash -n`（不适用于 PowerShell）。
fmt/API/重复台账通过不代表 Windows 脚本可运行。

## 6. 未验证项与剩余风险

- **所有 Windows 实机项均未验证**：MSVC/FFmpeg 构建、embed-resource 图标、脚本语法与参数绑定、七类 DLL 和全部依赖复制、
  zip/清单、负向守卫实际退出码、无 FFmpeg 干净机器双击开窗、Explorer/任务栏/Alt-Tab 图标、导入/预览、MP4/WAV 导出、
  直接/传递依赖解析与 `ffmpeg -buildconf`。
- `bin\` 全 DLL 策略不能发现其他目录或延迟加载依赖；必须在干净机器用 dumpbin + Dependencies 递归核对实际加载路径。
- configuration 中的 `--enable-libopenh264` 是打包必要条件；其实际编码能力、OpenH264 运行库解析与导出仍必须实机验证。
- 文件名黑名单不是完整许可证审计；OpenH264 及其他第三方 DLL 的许可文本、源码义务和专利口径仍需发布前逐项核对。
- 强制 avfilter/avdevice/libopenh264 是有意的发布包策略；裁剪这些组件的特殊 FFmpeg 前缀会被拒绝。
- 失败的负向打包不会自动删除上一轮 zip；验证清单要求独立临时 `CARGO_TARGET_DIR`，避免残留产物误当新结果。
- 仍未提供 MSI/Inno Setup 安装器；本路目标只是解压即用的自包含目录/zip。
