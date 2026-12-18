# Wave 3 状态（配额中断记录，2026-12-18 18:05 CST）

> 17:57–17:58 六名 Wave 3 成员（settings-base + A–E）被 API 429「5 小时使用上限」终止（model sent to API: claude-opus-5，重置 22:12:27）。
> 主会话未受影响，已做：①六个 worktree 的未提交改动各自提交成 WIP commit（明确路径，无 `git add -A`，保住全部改动，工作树干净）；
> ②Leader 单会话完成并入 main：测试夹具隔离（`7436c84` + `b8f1480`）与设置基座 `editroom-settings`（`f00d2a0`）。
> 22:12 配额重置后由监督者叫醒，按原工单从各 worktree 原地续派（不重做）。

## 已并入 main（配额中断后单会话完成）

| 内容 | 提交 | 说明 |
| --- | --- | --- |
| 测试夹具隔离（b68ccaf，来自 team/mcp-export-parity3） | `7436c84` | export/editor `case_dir` 唯一目录；media 夹具私有暂存+原子 rename；Leader 复核 diff |
| 夹具隔离补全 | `b8f1480`（`fix/fixture2` 的 `9256080`） | 并发跑两次 `cargo test -p editroom-export --test plan` 发现 `eq-fallback` wav 仍共享（pid 唯一但其 `next_id()` 每进程从 0 起）；改 `common::case_dir`；editor `fixture-failure` 与 analysis `scratch` 也改每调用唯一；并发双跑 27+27 通过 |
| `editroom-settings` 基座（Wave 3 Owner 铁律） | `f00d2a0`（分支 `a909d13`，续原 WIP `314703c`） | 补齐 RED 骨架 `store.rs`（热加载 mtime+size、原子写保留未知键、损坏/不可读处理、stamp/snapshot）；修 path 空 HOME、value 浮点测试、threads 并发测试；`docs/SETTINGS.md` 20 键表；39 测试 + clippy 干净；合并后 `gates.sh` 10 项全 0 |

## 配额中断后单会话追加合并（18:20–18:55）

| 内容 | 提交 | 说明 |
| --- | --- | --- |
| 设置基座 `editroom-settings` | `f00d2a0` | 见上表 |
| magic 读设置文件、移除 `EDITROOM_MAGIC_REMOTE`/`ALLOW_INSECURE_HTTP` env 开关 | `65b49f4`（分支 `886e0fb`，`team/settings-magic`） | `ProviderSettings::from_env()` 保留名字但委派 `from_settings()`；凭据仍 env；配置 env 仅设置键为默认值时回退；新测试证明旧 env 开关被忽略、改文件无需重启生效 |
| analysis 配置读设置文件 + 5 个 `analysis.*` 新键 | `d8b6a48`（分支 `a9467df`，`team/analysis-real3` 续做后合并） | `AnalysisConfig::load()`/`from_settings()`；`whisperEnabled`/`taggerEnabled` 只认设置文件；路径/命令设置优先、旧 env 仅回退；键表/测试/`docs/SETTINGS.md` 更新 |

| MCP 读设置文件（`mcp.allowDownload`/`mcp.port`）+ `get_settings`/`set_setting` 工具 | `c3444f6` 合并（见 git log） | 用 `editroom-settings` 重写 WIP `settings.rs`；`--port` 缺省取 `mcp.port`；工具白名单写设置文件立刻生效；`download.rs`/`analysis.rs` 仍为未接线 WIP（22:12 后续 C） |

## 18:45–19:20 单会话续推进（A/B/E WIP 收尾）

| 内容 | 提交 | 说明 |
| --- | --- | --- |
| B 渲染 ClipEffects（mask/chroma key/grain/hue-sat/levels/drop shadow）+ Arc 保持 Send | `10e6bc1`（分支 `9b0670d`） | 修完 effects 7 个测试（按原版 ClipEffects.swift 语义）；127 render 测试通过；shaping/reframe/Reverser/HEVC alpha/HDR 仍待续 |
| A 编辑器 setter（text style/transform/opacity/blend）+ cutToBeat 命令 + app Cut to Beat 接线 | `f20d30e`（分支 `5da5152`） | 17 command 测试通过；app 解码选中音频剪辑用 `editroom_audio::detect_beats` 并调 `Editor::cut_to_beats`；Settings 面板/检查器 UI/多标签/真窗口截图待续 |
| E 真上屏脚本实跑 + 阻塞记录（Screen Recording 权限未授予→1000×1000 占位图） | `cf45a7e` 合并 | Linux colima 未跑完、Windows 未实机；记录在 `docs/evidence/p2/wave3-platform/REPORT.md` |

## 各 worktree 现状（全部已合并清理，0 个残留 worktree）（WIP 已提交，待 22:12 后原地续派）

| 路 | worktree / 分支 | WIP commit | 中断时进度（来自成员最后输出/工作区） | 续派要点 |
| --- | --- | --- | --- | --- |
| A | `ui-parity3` / `team/ui-parity3` | `48ac725` | 已在 `editroom-editor` 写 setter / cut-to-beat 编辑（commands.rs/document.rs/tests 改动），app 侧未开始 | 合入 main（含 settings crate）→ 完成 editor setter + 检查器可编辑/文本/变换、`.cube` 加载、Audio Scrubbing、cut-to-beat、多标签、Magic provider 可操作、Settings 面板接 `editroom-settings`、E2E 扩覆盖、真窗口截图 |
| B | `render-parity3`（**ClipEffects 已并入 main**；shaping/reframe 等仍待续） | `120c711` | 新增 `effects.rs` 并改 color/compositor/frame/lib/project/spec/text/Cargo（在写 ClipEffects 渲染初期） | 6 项渲染缺口逐项做完（effects、cover 画布 reframe、shaping、Reverser、HEVC alpha、HDR/Log） |
| C | `mcp-export-parity3`（**已部分并入 main**：夹具隔离 + settings 接线） | `9ad166e`（在 `b68ccaf` 之上） | 已提交夹具隔离（已另并入 main）；WIP 新增 `analysis.rs`/`download.rs`/`settings.rs` 骨架 + Cargo 改动 | 13 工具 + 7 受限项；`download_media` 开关改读 `editroom_settings` 的 `mcp.allowDownload`（**不得用 env**）；`get_settings/set_setting` 工具；长工程导出内存；门禁证据归并 |
| D | `analysis-real3`（**已并入 main `d8b6a48`**，见 §已并入） | `d5e8e82` | 外盘已装 whisper.cpp（`/Volumes/DataExt/tmp/tools/whisper.cpp`，94M）与模型（`/Volumes/DataExt/tmp/models/whisper`，606M，sha256 与 HF LFS 匹配）、夹具；crate 新增 `config.rs`/`examples/real_models.rs`/tests 并改 cache/lib/tags/whisper_cli（配置装载收敛中） | 配置改为 `editroom_settings` `analysis.*`（行为开关 `analysis.whisperEnabled` 不得用 env）；跑真实转写/CLIP/搜索基准与 WER/CER；降级体验；证据 |
| E | `platform-onscreen3` / `team/platform-onscreen3` | `0ae6b42` | colima 曾以 `COLIMA_HOME=/Volumes/DataExt/tmp/colima` 启动并构建镜像（已 `colima stop`，外盘 9.4G VM 数据保留可复用）；`scripts/onscreen-capture.sh` 已写；Linux/Windows/上屏均未完成 | 续 colima（外盘、4C/6G）跑 Linux build/test/Xvfb；Windows 交叉检查；真窗口截屏/present 帧率/可听设备同步；清理记录 |

（`settings-base` worktree 已合并并移除。）

## 内盘/外盘审计（回应「编译中间文件不要放内盘」）

- 本波所有 cargo target 目录均在外盘（cargo 包装函数按 worktree 根给出 `/Volumes/DataExt/tmp/cargo-targets/<repo>-<hash>`；`render-parity3` 25G、`integration-parity` 8.6G 均在外盘）。
- colima VM/镜像：`COLIMA_HOME=/Volumes/DataExt/tmp/colima`（9.4G，外盘）；whisper.cpp 与模型：`/Volumes/DataExt/tmp/tools|models`（外盘，不入库）。
- 内盘（`/System/Volumes/Data`）本轮未发现 >30M 的新增构建中间文件；仅 `/private/tmp` 下少量日志/测试目录（KB–MB 级，如 `e2e-save` 5.4M、`editroom-w2` 3.7M），`/private/tmp/claude-501`（会话日志 243M）由 harness 管理。内盘余量 29 GiB。
- 续派纪律不变：构建/模型/VM 数据只落外盘；重构建错开；全机 cargo 并发 ≤ -j 8。

## 配额中断影响

- 6 路各损失约 25–30 分钟吞吐（17:57 → 22:12 无法起成员，约 4 小时 15 分 wall-clock 延迟）；单会话期间完成 3 项合并（夹具隔离×2、settings 基座），其余 5 路保留 WIP 待续，无改动丢失。

## 21:35 配额恢复后最终收尾（2026-12-18 深夜）

- 试探成员确认 429 消失后，五路从 main `3d2bf04` 新建 worktree 并行完成，全部经非作者独立评审 → P0/P1 修复或裁决 → 原评审者复核 delta → 合并 `--no-ff`：
  - D 真实模型分析 `team/analysis3d` → `6de223e`（ACCEPT，P1×2 修复）
  - B 渲染缺口 `team/render3b` → `3abc2fa`（ACCEPT，P1×4 修复）
  - C MCP 与导出 `team/mcp3c` → `53f7037`（ACCEPT，P1×2 修复；Leader 裁决 `mcp.allowDownload` 移出 MCP 可写白名单）
  - A 界面与编辑器 `team/ui3a` → `d009251`（ACCEPT，P1×2 修复；合并 main 后 E2E 206 步）
  - E 平台与真上屏 `team/platform3e` → `72150a4`（ACCEPT WITH CHANGES 后 3 个小 P2 修完；Linux 合并后 998/1000→kerning 测试修后推算 999/1000，ext4 单测通过）
- 另修：`8e4c5fb` 删 `docs/SETTINGS.md` 合并重复标题；`1098f29`（在 E 分支）修 Linux 字体下 shaping 测试度量口径。
- 文档：`docs/REVIEW-P3.md`（全部评审与裁决留痕）、`docs/FULL-PARITY.md` 回填（§1–§12 + Wave 3 结果表）、`docs/issues/README.md` 增补 7–11。
- D+B+C+A 合并后干净 main `8e4c5fb` 复跑 `scripts/gates.sh` 10 项全 0（GATES GREEN）。E 合并后最终门禁见 `docs/evidence/p2/wave3-final-gates/`。
- 已知过程瑕疵：E 分支合并 main 的提交 `e7ea449` 缺 `Co-Authored-By` 署名行（按约定不改写历史，仅记录；后续合并均带署名）。
- 未完成/阻塞（不写成已做）：真窗口上屏截屏、present 帧率、可听设备时钟音画同步（21:36 仍锁屏，`screencapture` 全黑）；Windows 实机验证；Linux `smoke.sh`（GPUI 0.3.0 未实现 `render_to_image`，Xvfb 截图已证窗口可渲染）；`package-linux.sh`/AppImage/Wayland/Xvfb E2E；长工程 1h 多轨音频导出实跑（外推 ~7.8 GiB 风险已记录）。详见 `docs/FULL-PARITY.md` §10 与 `docs/REVIEW-P3.md`。
