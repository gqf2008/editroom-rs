# 发布前文档与第三方 Rust 依赖声明（release-docs16，未发布）

> 分支 `team/release-docs16`，基点 main `0290d3b`；只改文档与新增独立生成脚本，不改 Rust
> 代码、`Cargo.lock`、依赖或三平台打包脚本（`package-macos.sh`/`package-linux.sh`/
> `package-windows.ps1`），不打 tag、不改版本号、不 push、不合并。工作当时版本的 `Cargo.toml`
> 为 `0.1.0`。

## 1. 交付内容

- `CHANGELOG.md`（新增）：Keep a Changelog 结构 + SemVer；写入 `## [0.1.0] - 2026-12-22`，
  明确标注**未公开发布**（待 Owner 确认）；按功能域概括已交付功能（编辑/时间线、调色、转场/
  合成/文字、音频、字幕/转写、媒体库/搜索/Magic、MCP、导出、国际化、设置/主题、图标、
  macOS 外部终止、三平台自包含打包、门禁与证据）；Known limitations 引用 `docs/PLATFORM.md`
  §3/§4、issues 3/10/28/32/33/41/43/44/46/47，未夸大未验证项。
- `docs/RELEASE.md`（新增）：当前发布状态一览、版本/CHANGELOG/发布说明要求、干净 main 门禁
  （`scripts/gates.sh` 10/10 与独立索引/依赖检查）、三平台打包命令与产物清单（macOS
  `package-macos.sh` + 通用公证步骤；Linux `package-linux.sh` + AppImage 状态；Windows
  `package-windows.ps1` + `WINDOWS-VALIDATION.md`）、产物哈希口径与 Wave 15 一次构建参考哈希、
  许可与第三方声明、打 tag/对外发布须 Owner 确认、发布前检查清单。未声称已发布。
- `README.md`（更新）：开头状态改为 0.1.0 未发布；新增「安装与运行（用户）」小节
  （macOS 拖入 Applications、Linux 解压运行 AppRun 或 AppImage、Windows 解压双击
  `Editroom.exe` 并标注未实机/草稿状态、开发者 `cargo run -p editroom-app` 仍可用），并链接
  `docs/RELEASE.md`、`docs/PLATFORM.md`、`CHANGELOG.md`、`docs/THIRD-PARTY-RUST.md`。
- `scripts/gen-third-party-notices.py`（新增，零外部依赖、离线、可执行）：调用
  `cargo metadata --format-version 1 --locked --offline` 读取由 `Cargo.lock` 钉死的解析图，
  不下载 crate、不输出本地路径；收集每个包的 name/version/license/license-file/repository，
  缺失 `license` 记为 `NOASSERTION` 并在摘要列出，输出稳定排序（名称大小写不敏感、版本数值段）。
  `--check` 校验 `docs/THIRD-PARTY-RUST.md` 是否最新（缺失/过期 rc 1）。
- `docs/THIRD-PARTY-RUST.md`（生成并提交）：生成说明、统计、许可表达式分布、许可 token 出现
  次数、含 copyleft/弱 copyleft 条款的包、728 个第三方包逐包表格（name/version/license/
  license-file/repository）与 15 个 workspace 成员表。
- `docs/issues/README.md`：仅更新 issue 47 状态单元格，标注文档部分已完成、正式发布动作与
  macOS 公证仍待 Owner；未改其它行。

## 2. 第三方 Rust 依赖统计（`cargo metadata --locked --offline`）

- 解析包总数 743 = 第三方 registry 包 **728** + workspace 成员 15（均为 MIT，第一方，不计入
  第三方表格）。
- 有 `license` 字段的第三方包：728 / 728。
- `NOASSERTION`（缺失 `license` 字段）：**0 个**（无；脚本在缺失时自动列出）。
- 声明 `license-file` 字段的第三方包：0。
- 缺 `repository` 字段的第三方包：1 个——`tiny-keccak 2.0.2`（license `CC0-1.0`）。
- 按许可表达式（第三方，前 10）：`MIT OR Apache-2.0` 326、`MIT` 143、
  `Apache-2.0 OR MIT` 65、`Apache-2.0` 35、`MIT/Apache-2.0` 32、`Unicode-3.0` 22、
  `Zlib OR Apache-2.0 OR MIT` 20、`Unlicense OR MIT` 11、`BSD-3-Clause` 9、
  `Apache-2.0/MIT` 8；完整表达式分布与逐包表见 `docs/THIRD-PARTY-RUST.md`。
- 许可 token 出现次数（拆分 OR/AND/`/`）：MIT 637、Apache-2.0 523、Zlib 33、Unicode-3.0 24、
  BSD-3-Clause 14、Unlicense 13、BSD-2-Clause 7、Apache-2.0 WITH LLVM-exception 5、ISC 5、
  CC0-1.0 3、MPL-2.0 3、CDLA-Permissive-2.0 2、LGPL-2.1-or-later 2、WTFPL 2、0BSD 1、
  BSL-1.0 1、GPL-2.0-only 1、MIT-0 1、NCSA 1。
- 含 GPL/LGPL/MPL 条款的包（均为声明表达式，未改依赖）：
  `cbindgen 0.28.0`（MPL-2.0）、`dwrote 0.11.5`（MPL-2.0）、`option-ext 0.2.0`（MPL-2.0）、
  `r-efi 5.3.0` 与 `7.2.0`（`MIT OR Apache-2.0 OR LGPL-2.1-or-later`，可选分支）、
  `self_cell 1.3.0`（`Apache-2.0 OR GPL-2.0-only`，可选分支）。
- 许可评估：多数为 MIT/Apache-2.0/BSD/ISC 等宽松许可；MPL-2.0 三个包与含可选 GPL/LGPL
  分支的两个包已列入文档和 `docs/RELEASE.md` 待发布前法律审核。未联网下载任何 crate，
  未读取/分发许可全文；清单只是元数据，不是法律意见。

## 3. 命令与退出码

| 命令 | 退出码 | 摘要 |
| --- | ---: | --- |
| `python3 scripts/gen-third-party-notices.py` | 0 | 写出 `docs/THIRD-PARTY-RUST.md`（865 行） |
| `python3 scripts/gen-third-party-notices.py --check` | 0 | `docs/THIRD-PARTY-RUST.md is up to date (865 lines)` |
| `cargo fmt --all -- --check` | 0 | 无 Rust 改动，仍通过 |
| `scripts/api-snapshot.sh --check` | 0 | `public API snapshot is up to date` |
| `python3 scripts/dup-ledger.py --check` | 0 | `no unlisted duplicates, 1 ledger row(s) valid`（新脚本未构成近似重复） |
| `python3 scripts/dup-ledger.py --selftest` | 0 | `selftest ok` |
| `grep -Rn '/Users/'`（新文档/脚本/README） | 1 | 无匹配（新生成的 `docs/THIRD-PARTY-RUST.md` 与脚本不含本地用户路径） |

未运行全量 `scripts/gates.sh`（Rust 代码/Cargo.lock/打包脚本均未改动，按派工约定只跑上述
无 Rust 改动检查）。`scripts/gates.sh` 未修改，未把新脚本的 `--check` 加进 10 项门禁；
`docs/RELEASE.md` 已把它列为发布前独立检查。

## 4. 遗漏与未验证项

- **未发布**：未打 tag、未改版本号（仍 0.1.0）、未 push/合并、未对外发布；正式发布动作与
  macOS 公证上传仍待 Owner 确认。
- **macOS 公证**：由另一路推进；`docs/RELEASE.md` 只写通用手工步骤（`notarytool`/`stapler`/
  `spctl`），未运行、未验证，也不含凭据。
- **平台实机项**：macOS 未在无 Homebrew 实体机/x86_64/低版本系统验证、未公证；Linux AppImage
  未产出、实体机/其它发行版/x86_64/Wayland 桌面未验证；Windows 从未实机运行
  （`package-windows.ps1` 仍为草稿）。`docs/RELEASE.md`/`CHANGELOG.md` 均按未验证标注。
- **法律/许可**：未获取或分发第三方许可全文，未做 OpenH264 专利条款、Linux 23 个随包库全文
  或 Rust 依赖的最终法务审核（issue 47）；`NOASSERTION` 当前为 0，但若未来 manifest 缺失
  `license`，脚本会列出并需补全。
- **生成环境**：`--check` 依赖本机 `cargo` 与已缓存的 registry 元数据（`--offline --locked`）；
  没有本机缓存的干净环境无法运行 `cargo metadata --offline`（错误信息写 stderr、rc 2），
  这是离线约束，不是内容漂移。
- **README 平台标注**：macOS「13+」是 `LSMinimumSystemVersion=13.0` 声明最低版本，实际只在
  macOS 27.2.1 arm64 验证；Linux glibc 2.39 为构建基线；已在 `docs/PLATFORM.md` §3/§4 与
  CHANGELOG 已知限制中保留。
- **范围**：未更新 `docs/PLATFORM.md`、`docs/FULL-PARITY.md`、`docs/REVIEW-P4.md` 等其它文档；
  `docs/issues/README.md` 只动 issue 47 状态单元格，若另一路同时改该文件需 Leader 合并处理。
