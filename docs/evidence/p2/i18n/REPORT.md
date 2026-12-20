# i18n 交付报告（zh-Hans / zh-Hant / ja / en）

> 分支：`team/i18n`（worktree `.worktrees/i18n`，基线 `main` `9f1800c`）
> 证据生成时间：2026-12-20（+0800）；机器：macOS arm64（Darwin 27.2.0），宿主系统首选语言
> `zh-Hans-CN`。会话状态：**未锁屏**（`e2e.log` 的 `lock state: unlocked`）。
> **证据出处**：离屏证据在收尾修复提交 `71f5907` 的干净工作树上重跑（`e2e.log` 头部：
> `git HEAD: 71f5907…`、`uncommitted files: 0`）；真窗口截图在解锁会话里分四次运行
> （`capture.log` 头部依次为 `HEAD 447ff79 / da9be65 / 8839c23 / 213ed4f`、`uncommitted=0`、
> `session=unlocked`）；证据文件本身在随后的提交里入库。
>
> **Issue 29 增补（2026-12-20，分支 `team/i18n-followup29`）**：本文件 §1–§7 是 Wave 5
> `team/i18n` 的原始交付记录；issue 29 的四项（后端结构化文本本地化 / `system` 运行中跟随 /
> Linux CJK 字体验证 / 四语全量上屏）的增补结果见文末 **§8–§12**（其中 §3/§7 的「未译」条目
> 已被 §8/§11 收窄，以 `docs/I18N.md` 为准）。

## 1. key 数量与语言条数

| 项 | 数量 |
| --- | ---: |
| `i18n::Key::ALL` 的 key 数 | **399** |
| 每语言译文条数（`en` / `zh-Hans` / `zh-Hant` / `ja`，穷尽 `match`） | **399 × 4 = 1596** |
| 带占位符/格式说明符的模板（四语占位符签名一致由测试保证） | 约 60 |
| 英文单复数成对 key（`*_one` / `*_other`） | 5 对（10 key） |
| Settings 键说明（`settings.doc.*`，覆盖 `keys::all()` 26 个键） | 26 |
| 菜单/命令 key（5 个菜单名 + `Quit` + 59 条静态命令 + 动态 Add/Remove Captions） | 59+ 条 |
| 新增/修改测试 | app 126 通过（原 109，新增 17：i18n 13 + main 菜单 3 + settings_ui 语言 1；含 `key_table_is_exhaustive` 与 `project_title` 测试）；settings 13 unit + 3 keys + 19 file + 4 其它 = 全部通过 |

> 399 个 key 里包含 `title.mcp_server`、`magic.needs_project`、`project.untitled`、`search.bool_yes/no` 等 app 层补充；`Key::ALL` 唯一性/覆盖性（`define_keys!` 宏生成 + `Key::COUNT`）、
> 全量非空、四语占位符签名一致、中文/日文抽样、系统语言映射、单复数、26 个 settings doc 映射、
> 编辑器命令 id 全覆盖、Look 显示名、字体 fallback、语言值校验/步进/热加载/不是 bool、
> `build_menus` 四语菜单名/命令/Quit/Captions 结构化状态/语言变化触发重建，均由 `cargo test` 覆盖。

## 2. 覆盖范围

见 `docs/I18N.md`「已翻译的覆盖范围」。要点：

- app 渲染路径全量：标题栏 pills、媒体库、预览空状态/Fit、时间线工具栏/轨道头/空提示/片段徽标后缀、
  检查器 8 个 section 及全部标签/按钮/提示/转场方向/曲线/内置 Look 显示名、导出面板全部选项与说明、
  4 个路径对话框与覆盖/未保存确认、状态条/toast（含英文单复数成对 key）、Search/Magic/Settings/MCP
  四个面板、Settings 26 条 key 说明、26 条键的本地化标签、菜单栏全部菜单名 + 59 条命令标题 +
  动态 Add/Remove Captions（`Backend::captions_removing` 结构化状态）。
- 三处英文文本逻辑改结构化：`widgets::toggle_chip(text, on, is_audio)`、
  `UiState::status_hold`（替换 `starts_with("Ripple"/"Sticky")`；所有 `ui.status` 赋值经
  `set_toast`/`set_hold_toast`/`clear_toast` 统一清零/置位，仅 Sticky trim 一处置位）、
  `captions_removing`。
- 评审修复（wave-5 独立评审 ACCEPT WITH CHANGES）：日文未保存对话框语法（去掉「の」）；
  转录术语统一（转录 / 轉錄 / トランスクリプト）；日文 Magic 名称统一「マジック」；Untitled
  显示标题本地化（`i18n::project_title`：未命名 / 未命名 / 名称未設定）；Search 状态布尔值
  本地化（是/否、是/否、はい/いいえ）；`Key::ALL` 穷尽覆盖测试；日文/中文字词打磨；
  `onscreen-capture.sh` 隔离设置固定 `app.language=en`；文档数字/描述修正；干净提交上重跑
  证据（见上「证据出处」）。
- 字体/排版：根字体与 `paint_text`/`text_width` 按语言挂 CJK `FontFallbacks`；`label_tracked` 对
  非 ASCII 跳过；日文检查器标签列（`label_width` +28、`fade_label_width` +38）与导出标签列
  （`export_label_width` +22）加宽；`cycle_row` 截断；Settings key doc 去单行截断可换行；Magic
  面板可纵向滚动。四语离屏截图按 1:1 检查：无豆腐块（日文假名/汉字与繁体字形正常），日文
  检查器 `フェードイン/フェードアウト`、`ミッドトーン`、导出 `クロップ中心 X`、Settings
  `app.language` 行与长说明均完整显示（修正了初版日文 fade 标签换行与 `Local rules (default)`
  未译的两处问题后重拍）。

## 3. 未翻译 / 未覆盖（如实）

- 后端 crate（editroom-editor / project / media / render / export / analysis / magic）产生的
  错误与状态文本保持英文；app 层前缀已译（`Open failed: {}` 等），`{}` 内详情保留英文。
- **Magic 面板已译框架/按钮/隐私说明/provider 头与 app 层 provider/plan 摘要/检查结果，但**：
  - Magic 计划预览行（`m.lines`，`editroom-magic::describe_edit` 的英文模板，如 `Trim head of …`）
    **未译**；provider 的 `provider.status`（如 `offline rule planner; nothing leaves this machine`）、
    历史提示词按原文显示；Search 的 `Transcription:` / `Tagging:` 值（provider 状态串）、
    `Analysis note:` 的 note 与搜索状态末尾 reason 为后端英文。均写入 `docs/I18N.md`「未翻译」。
- 内置 EQ 预设名、Blend 模式名按项目数据原样显示（未改存储规范名）；转场徽标 `DIP/WIPE/DISS` 保留缩写。
- 项目未命名时**显示标题**已本地化（`Untitled` → 未命名 / 未命名 / 名称未設定：标题栏、标签页、
  未保存确认），但默认导出**文件名** `Untitled.mp4`（`cli::default_export_path`）与后端
  `project_name` 数据值仍是英文 `"Untitled"`（路径/数据，不是界面标题）。
- stderr 诊断、`--script`/CLI 输出、单位/缩写/路径/素材名/项目名不译。
- 译文由模型产出、按术语表核对，**未经母语者人工校对**。

## 4. 截图（离屏 `Window::render_to_image`）

路径：`docs/evidence/p2/i18n/shots/<lang>/`，四语各 9 张，共 **36** 张 PNG（约 16 MB）：

- `01_main`（标题栏 pills + 库 + 预览 + 检查器 + 时间线）
- `02_inspector`（选中片段后的交互检查器：日文标签列）
- `03_export`（导出面板）
- `04_settings`（Settings 顶部）、`04b_settings_language`（滚到底：`app.language` 行 + 26 条说明/隐私）
- `05_search`、`06_magic`、`07_mcp`
- `08_unsaved`（未保存确认面板）
- 另有 `shots/hot_reload_zh_hans.png`（`setting-external app.language zh-Hans` 热加载后）。

**真窗口（`screencapture`）四语核心截图**：见下 §4.1（2026-12-20 会话解锁后补拍，每语 6 张）。

### 4.1 真窗口四语核心截图（`scripts/onscreen-capture.sh`，未锁屏会话）

会话状态：`session=unlocked`（`capture.log` 头部）；启动前 `caffeinate -d -i -u -t 3600`
保持唤醒（结束后 kill），未改任何系统设置；每次启动使用输出目录下的独立隔离设置文件
（`app.language` 由 `ONSCREEN_LANG` 写入），未读写用户真实设置。命令（四语各一次）：

```bash
ONSCREEN_SHOTS=core ONSCREEN_LANG=<lang> CARGO_JOBS=2 \
  scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen/<lang>
```

核心 6 镜头：`01_editor_paused`、`02_playing`、`02b_playing_later`、`03_export_panel`、
`04_magic_panel`、`05_graded`，项目由真实测试素材（`.media/clip-a.mp4`、`clip-b.mp4`、
`clip-c.mov`、`music.m4a`）经 app 自身 CLI 导入保存为 `real-media.room`。

| 语言 | 路径 | 张数 | PNG 总计 | 分辨率 | YAVG（亮度均值） | 颜色数 | 日志 |
| --- | --- | ---: | ---: | --- | --- | --- | --- |
| en | `docs/evidence/p2/i18n/onscreen/en/` | 6 | 3.41 MiB | 2940×1846 | 39.6–59.8 | 19162–25314 | `capture.log` |
| zh-Hans | `docs/evidence/p2/i18n/onscreen/zh-Hans/` | 6 | 3.43 MiB | 2940×1846 | 40.7–59.7 | 19262–25314 | `capture.log` |
| zh-Hant | `docs/evidence/p2/i18n/onscreen/zh-Hant/` | 6 | 3.44 MiB | 2940×1846 | 40.8–59.7 | 19261–25314 | `capture.log` |
| ja | `docs/evidence/p2/i18n/onscreen/ja/` | 6 | 3.49 MiB | 2940×1846 | 39.6–59.8 | 19163–25315 | `capture.log` |

- 共 **24 张**真窗口 PNG，PNG 合计 **13.77 MiB**（`du -sh onscreen` 14M），每张 0.57–0.68 MB。
- **非空白确认**：逐张用 Pillow 计算 8-bit 灰度均值 YAVG（每张 39.6–59.8，远高于空白图）与
  颜色数（1.9 万–2.5 万），并转 JPEG 目检 `ja/01`、`ja/05`、`zh-Hant/03`、`zh-Hans/04`、`en/02`：
  真实窗口（含原生红绿灯按钮/系统标题栏）显示真实素材画面与对应语言界面，日文假名/汉字、
  繁体/简体字形无豆腐块、无截断；`ja/05_graded.png` 的检查器含 `フェードイン/フェードアウト`、
  `シーケンス`、`ゴールデンアワー` 等本地化标签。
- **stable 口径**：暂停/面板类 4 张/语（`01`、`03`、`04`、`05`）用 `capture_stable`——连续两次
  `screencapture -x -o -l <windowid>`（间隔 0.4 s）PNG sha256 逐字节相同才记录 `stable=yes
  (captures=2)`；播放类 2 张/语（`02`、`02b`）在 `script MARK 02_ready` 后单次抓拍（画面在动，
  不做双抓字节比较），日志记 `SHOT OK` 与 sha256。窗口 id/bounds 见各语言 `capture.log`。
- 每语记录：`shots=core`、`lang=<lang>`、`HEAD <提交>`、`uncommitted=0`、`display=2560x1664`
  （2× captured 2940×1846）、`system_look=light`、`ONSCREEN-CAPTURE OK: 6 shots`；四语脚本
  退出码全 0。
- 仍缺（如实）：四语真窗口只拍了 `ONSCREEN_SHOTS=core` 的 6 个镜头；全量 14 镜头里的
  `06_export_crop`、`07..11_theme_*`、`12/13_search_*` 未四语上屏补拍；
  Settings/Search/MCP/未保存确认面板的真窗口截图仍只有离屏图（`shots/<lang>/`）；
  真窗口上屏未跑带真实分析 provider 的 Search 镜头。

## 5. 命令与退出码

| 命令 | 退出码 | 记录 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app -p editroom-settings --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -p editroom-settings -j 2` | 0 | app 126 + settings 13/3/19/4/1 全过 |
| `scripts/api-snapshot.sh --check` | 0 | `docs/api/PUBLIC-API.md` 已按流程重生成（新增 i18n 公开项、`project_title`、`app.language`、`toggle_chip` 签名、宏生成的 `Key`） |
| `python3 scripts/dup-ledger.py --check` | 0 | `no unlisted duplicates, 1 ledger row(s) valid` |
| `CARGO_JOBS=2 scripts/e2e-i18n.sh` | 0 | 在干净提交 `a7bb5ea` 上重跑：`e2e-i18n OK (36 offscreen shots)`；`e2e.log`（四语 + 热加载 + 新增 `dialog_unsaved_body`/`project_title`/`search_bool_*` 断言，stdout 0 bytes，`uncommitted files: 0`） |
| `CARGO_JOBS=2 scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（先跑 `scripts/gen-demo-media.sh` 生成 git-ignored `.media`） |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app` | 0 | `summary: runs=100 failed_runs=0` / `verdict: stable (exit 0)`；日志 `docs/evidence/p2/i18n/flake-hunt.log` |
| `CARGO_JOBS=2 scripts/e2e-wave3.sh` | 0 | `e2e-wave3 OK: 208 script steps, 8 screenshots`（首部固定 `app.language=en`） |
| `CARGO_JOBS=2 scripts/e2e-p2.sh` | 0 | `e2e-p2 OK: 91 script steps, export 442868 bytes, 8 screenshots`（评审修复后重跑；未复现 issue 25 的 step 86 超时；新增 2 步为 `setting-set app.language en` + 断言） |
| `CARGO_JOBS=2 scripts/e2e-wave4.sh` | 0 | 评审修复后重跑：`e2e-wave4 OK: 106 script steps, 13 screenshots`（首部固定 `app.language=en`） |
| `ONSCREEN_SHOTS=core ONSCREEN_LANG=<lang> scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen/<lang>`（en/zh-Hans/zh-Hant/ja） | 0 / 0 / 0 / 0 | 每语 `ONSCREEN-CAPTURE OK: 6 shots`；日志头 `session=unlocked`、`uncommitted=0`、HEAD 见要求 §4.1 |
| `bash -n scripts/onscreen-capture.sh` | 0 | 语法检查通过 |
| `shellcheck -x scripts/onscreen-capture.sh` | 1（仅 info） | 3 条既有 info（SC1091 source 不跟随 / SC2329 cleanup 函数间接调用 / SC2012 ls），与 `447ff79` 前基线相同；无 warning/error；另测非法 `ONSCREEN_LANG=fr` 退出码 2 |

## 6. 设计要点

- `app.language` 是设置文件键（非环境变量）；`system` 解析用已在 `Cargo.lock` 的
  `sys-locale = "=0.3.2"`（MIT OR Apache-2.0；unsafe 封装在依赖内部，`editroom-app` 仍
  `#![forbid(unsafe_code)]`）。Settings 面板 `‹ value (resolved) ›` 步进，写入走 `Settings::set`；
  外部改文件热加载；菜单栏 150 ms 轮询把当前 `Lang` 纳入比较，语言变化重建菜单。
- 翻译表在 `crates/editroom-app/src/i18n/`：`Key` 枚举 + 四语穷尽 `match`，`tr`/`tr_plural`；
  带参句子用 `crate::tf!(i18n::t(Key::X), …)`（`fmt_text` 支持 `{}`/`{:.N}`/`{:+.N}`）；
  `settings_doc_key` 与 `command_key` 维护 app 层映射并有覆盖测试。
- 不改 `editroom-editor` 命令表与 `editroom-settings::Key.doc` 语义（只新增 `app.language` 键及
  其 doc）；公开 API 快照按流程更新。
- 旧 E2E 在隔离设置文件里 `setting-set app.language en`（`e2e-wave3.sh` 在 `status_raw=missing`
  断言之后），保证英文状态文本断言与宿主系统语言（本机 zh-Hans-CN）无关。

## 7. 未验证 / 风险

1. 四语译文未经母语者校对（模型产出，按 `docs/I18N.md` 术语表核对）。
2. 真上屏四语截图已补拍 `ONSCREEN_SHOTS=core` 的 6 镜头（§4.1，24 张，非空白/无豆腐块已逐张
   确认）；仍未四语上屏的：`06`/`07..11`/`12..13` 全量镜头，以及 Settings/Search/MCP/未保存确认
   面板（只有离屏图）和带真实分析 provider 的上屏 Search 镜头。
3. `app.language = system` 运行中跟随系统语言切换：`Workspace::render` 的同步由设置文件 stamp
   变化触发；未验证切系统语言后无需重启即跟随（重启或改设置文件会重新解析）。
4. Linux（Noto Sans CJK）/Windows（Microsoft YaHei/JhengHei/Yu Gothic）字体 fallback 已配置但
   未在真机验证。
5. 后端 crate 的英文状态/错误文本、Magic 计划预览行未本地化（见 §3 与 `docs/I18N.md`）。
6. RTL 不在本期范围。
7. 翻译后的布局只在四语主界面/检查器/导出/Settings/搜索/Magic/MCP/未保存面板离屏截图上核对；
   未逐一穷举所有动态组合（如超长项目名/素材名与 CJK 标题混排）。


## 8. Issue 29 增补（分支 `team/i18n-followup29`，基线 `f7f2241`）

### 8.1 结构化文本本地化（issue 29 (a) 的关键子集）

| 项 | 内容 |
| --- | --- |
| 新增 key | **91**（`Key::ALL` 399 → **490**；四语穷尽 `match`，490 × 4 = 1960 条译文；评审 P2-2 补了 Magic Grade 的 `MagicLineGradeSaturation` / `MagicLineGradeTemperature` 两个 key） |
| Magic 计划预览行 | 新模块 `crates/editroom-app/src/i18n/magic.rs`：`describe` / `edit_label` / `describe_plan` 对 `MagicEdit` **25 个变体** + `MagicGradeKey` / `TransitionKind` / `ZoomMode` / `MuteTarget` / `ClipKind` / `TrackKind` 穷尽 `match`（新增变体编译失败）；Magic 面板 `m.lines` 的 `N. [label] description` 行与 `m.summary` 改用它；`editroom_magic::describe_edit` 不改（CLI/MCP/日志仍英文）；语言变化时 `ensure_magic_localized` 用已存 `MagicPlan` 重算 |
| Magic provider 可用说明 | `provider_status_line` 按结构化 provider 名（`local` / `openai-compat` / `anthropic-compat` / `apple-local`）映射四语；未知名字回退后端 `note`；`ensure_provider_statuses` 在语言变化时重建行 |
| Search provider 状态行 | `SearchMsg::Index` 携带结构化 `ProviderStatus`（不再是预拼英文串）；`query_index` 按 `(provider, available, reason)` 本地化可用句、无 reason 回退与未就绪占位；`refresh_search` 比对 `search_lang` 在语言变化后重新发布 `SearchView` |
| 仍英文（后端自由文本） | 逐类精确清单见 `docs/I18N.md`「未翻译」：Magic provider `unavailable_reason`（`provider.rs:653-727` 5 种句式 + URL 校验 + `apple-local`）、`m.applied`/`m.error`、provider Check probe 错误、Search 的 whisper/tagger reason（`whisper_cli.rs:353-395`、`tags.rs:790-803`）、`Analysis note`、降级 reason、导出 `ExportError` 与其它 crate 错误 |

新增单测（app 133 通过，原 126，+7）：
- `i18n::magic::tests::every_magic_edit_variant_has_a_description_in_all_four_languages`（25 变体 × 4 语非空、无残留占位符）
- `i18n::magic::tests::descriptions_are_actually_localized_and_keep_the_format`（四语互异 + 英文/中/日抽查）
- `i18n::magic::tests::plan_lines_are_numbered_and_labeled_in_the_requested_language`
- `backend::editor::wave1::tests::magic_provider_status_lines_are_localized_by_provider_name`
- `backend::editor::search::tests::search_provider_status_values_are_localized_from_the_structured_status`
- `i18n::tests::system_language_follow_resolves_injected_locales_and_detects_changes`、`tests::system_language_follow_switches_and_moves_the_menu_state`（见 §9）

### 8.2 `app.language=system` 运行中跟随（issue 29 (c)）

- 实现：`crates/editroom-app/src/main.rs` 的 150 ms 菜单/命令轮询每 20 拍
  （`LANGUAGE_POLL_TICKS = 20`，约 3 s）读 `app.language` 与 `i18n::system_locales()`，调用纯函数
  `i18n::follow_language(choice, current, &locales)`（`system` 经 `resolve_system_lang_from(locales)`
  用 `Lang::resolve` 的同一映射）：`Unchanged` 不做事；`Switch(lang)` → `i18n::set_current(lang)` +
  `cx.refresh_windows()` 重绘，`CommandStates` 带新 `Lang` 使菜单在下一拍重建。
- 单测覆盖：系统偏好不变 → `Unchanged`（无切换/无重绘/无菜单重建信号）；变为 `ja-JP` →
  `Switch(Ja)` 且 `CommandStates` 前后不等（菜单重建信号）；固定值（`zh-Hans`/`ja`）同样跟随；
  注入列表的回退（不支持语言跳过、空/未知回退英文）。
- **未验证**：真实切换 macOS 系统语言（会改宿主系统设置，按纪律未做）；只验证了逻辑与信号。

### 8.3 Linux CJK 字体回退（issue 29 (b)，colima 容器 + Xvfb）

- 脚本：`scripts/linux-i18n-capture.sh`（`bash -n` / `shellcheck` rc 0）。前提：colima VM
  （`COLIMA_HOME=/Volumes/DataExt/tmp/colima`，4C/6G）与容器 `editroom-linux`（停止的会 `docker start`）；
  默认 rsync worktree → `/Volumes/DataExt/tmp/editroom-linux/vm/src` 并在容器内
  `cargo build -p editroom-app --features evidence -j 2`；缺 `imagemagick`/`x11-utils` 或
  `fonts-noto-cjk` 时仅在容器内 apt 安装（不动宿主）。
- 抓图：`xvfb-run -a -s "-screen 0 1600x1000x24"` 下一次对 `en` / `zh-Hans` / `zh-Hant` / `ja` 各用
  独立隔离的设置文件（`EDITROOM_SETTINGS_PATH=<stage>/<lang>/settings.json`，内容
  `{"app.language":"<lang>"}`，不读写用户真实设置）启动真实 `editroom-app --new`，
  `scripts/lib/x11-capture.sh` 的 `x11_wait_window_id "editroom-rs"` 等窗口、
  `x11_grab_window <id>`（`import -window`）抓真窗口、ffmpeg `signalstats` `YMAX >= 32` 判非空白。
- 容器字体（`linux-i18n-capture.log`）：`fc-list :lang=zh` 30 faces、`:lang=ja` 30 faces；
  Noto CJK 家族含 `Noto Sans CJK JP` / `SC` / `TC`（即 `i18n::fallback_families` 的 Linux 回退名）。
- 结果（**第一次运行，HEAD f7f2241 + 未提交工作树（15 files）**；干净提交重跑见 §8.3.1）：

| 语言 | 证据 | 分辨率 | 大小 | YMAX | YAVG | md5 | 判定 |
| --- | --- | --- | ---: | ---: | ---: | --- | --- |
| en | `docs/evidence/p2/i18n/linux/shot-en.png` | 1480×940 | 53,535 B | 224 | 29.01 | `a896e5d2d2e3d8a321417d4727ebaa14` | nonblank |
| zh-Hans | `docs/evidence/p2/i18n/linux/shot-zh-Hans.png` | 1480×940 | 58,436 B | 224 | 28.99 | `bfc0b1f2f2ae49a5f1264e45a511cf6c` | nonblank |
| zh-Hant | `docs/evidence/p2/i18n/linux/shot-zh-Hant.png` | 1480×940 | 58,604 B | 224 | 29.00 | `77daec5aa2190a1dab0e3f40e801c2d2` | nonblank |
| ja | `docs/evidence/p2/i18n/linux/shot-ja.png` | 1480×940 | 62,888 B | 224 | 29.05 | `1594865ce5262c2cd5fbc85ef8a7ce20` | nonblank |

- 目检（转 JPEG 1600px）：四语窗口标题栏 pills（搜索/魔法/设置/导出、搜尋/魔法/設定/匯出、
  検索/マジック/設定/書き出し）、媒体库、空状态提示、时间线工具栏与轨道头全部为对应语言；
  简体/繁体/日文字形正确（`媒體`/`搜尋`/`匯出`/`視訊`/`音訊`/`設定` 与 `メディア`/`検索`/`書き出し`/
  `シーケンス`/`フィット` 等），**无豆腐块、无截断**；`FontFallbacks` 在 Linux 生效（未改
  `i18n::fallback_families`）。app 日志仅有 `libEGL warning: DRI3`（Xvfb 无硬件加速，正常）。
- 证据：`docs/evidence/p2/i18n/linux/`（4 张 PNG + 每语 `app-<lang>.log` + `linux-i18n-capture.log`）。
- **未验证**：Windows（无机器，保留 issue 29 待办）。

### 8.3.1 Linux 干净提交重跑（证据出处）

第一次运行是在未提交工作树（f7f2241 + 15 files）上做的；把代码/文档/脚本/证据入库后（`5d2d223`）
在干净树上重跑了一次（`COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=2
scripts/linux-i18n-capture.sh docs/evidence/p2/i18n/linux`，容器内先 rsync 该干净树并
`cargo build -p editroom-app --features evidence -j 2`）：
- 日志头：`HEAD: 5d2d2236dbbd967e02a9cf6add57601fbbbfcfa8 (uncommitted files: 0)`，
  `verdict: NON-BLANK`，`linux-i18n-capture: verdict=NON-BLANK`，脚本退出码 0。
- 四张 PNG 的 md5/大小与第一次运行**逐字节相同**（en `a896e5d2…` 53,535 B、zh-Hans
  `bfc0b1f2…` 58,436 B、zh-Hant `77daec5a…` 58,604 B、ja `1594865c…` 62,888 B）——渲染确定。
- 证据文件 `docs/evidence/p2/i18n/linux/` 当前内容即这次干净重跑的日志与 PNG（日志提交在
  `docs(evidence): rerun Linux i18n CJK capture on the clean commit 5d2d223`）。

### 8.4 四语全量真窗口截图（issue 29 (d)，`ONSCREEN_SHOTS=full`）

会话状态：**未锁屏**（每语 `capture.log` 头 `session=unlocked`；运行前 `pgrep -fl
"editroom-app|onscreen-capture"` 为空，期间 `caffeinate -d -i -u -t 3600` 保持唤醒、结束 kill）。
命令（四语各一次，按 `en` → `zh-Hans` → `zh-Hant` → `ja` 顺序串行）：

```bash
ONSCREEN_SHOTS=full ONSCREEN_LANG=<lang> CARGO_JOBS=2 \
  scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen-full/<lang>
```

镜头（14 个/语）：`01_editor_paused`、`02_playing`、`02b_playing_later`、`03_export_panel`、
`04_magic_panel`、`05_graded`、`06_export_crop`、`07_theme_system`、`08_theme_dark`、
`09_theme_grey`、`10_theme_amber`、`11_theme_light`、`12_search_tags`、`13_search_transcript`。
项目由真实测试素材（`.media/clip-a.mp4`、`clip-b.mp4`、`clip-c.mov`、`music.m4a`）经 app
自己的 CLI 写出 `real-media.room`；12/13 用外盘真实 CLIP tagger + whisper（`analysis-settings.json`
由 `ONSCREEN_LANG` 写入 `app.language`）。每次启动独立隔离设置文件，未读写用户真实设置。

| 语言 | 路径 | 张数 | PNG 总计 | 分辨率 | YAVG（逐张） | 颜色数 | stable | 日志头 | match |
| --- | --- | ---: | ---: | --- | --- | --- | --- | --- | --- |
| en | `docs/evidence/p2/i18n/onscreen-full/en/` | 14 | 8.78 MiB | 2940×1846 | 40.0–198.3 | 17692–90926 | 12/14 | `HEAD 77aad20 uncommitted=0` | `ONSCREEN-CAPTURE OK: 14 shots` |
| zh-Hans | `docs/evidence/p2/i18n/onscreen-full/zh-Hans/` | 14 | 8.82 MiB | 2940×1846 | 41.1–198.4 | 17786–90926 | 12/14 | `HEAD 77aad20 uncommitted=1` | 同上 |
| zh-Hant | `docs/evidence/p2/i18n/onscreen-full/zh-Hant/` | 14 | 8.83 MiB | 2940×1846 | 41.2–198.4 | 17785–90925 | 12/14 | `HEAD 77aad20 uncommitted=1` | 同上 |
| ja | `docs/evidence/p2/i18n/onscreen-full/ja/` | 14 | 8.96 MiB | 2940×1846 | 39.9–198.4 | 17693–90926 | 12/14 | `HEAD 77aad20 uncommitted=1` | 同上 |

- 共 **56 张**真窗口 PNG（`2940×1846`），合计 37,111,480 B ≈ **35.39 MiB**；四语脚本退出码
  全 0（首轮 `en` 在 `10_theme_amber` 偶发一次 `screencapture -l … failed`，随后同一分支另一次
  `en` 运行成功 14/14；最终入库的是干净树上这次完整四语运行的产物；第一次失败尝试的目录已删除，
  未入库）。
- `HEAD 77aad20` 是本次分支的文档提交（`5d2d223` 之后仅有 `docs/evidence/p2/i18n/linux/…log`
  的重跑日志提交；代码与 `5d2d223` 相同）。`zh-Hans`/`zh-Hant`/`ja` 头的 `uncommitted=1` 是
  同一循环里尚未提交的 `onscreen-full/en/` 输出目录（`git status` 计数），不是源码改动。
- **非空白**：逐张 Pillow 8-bit 灰度均值 YAVG 39.9–198.4（`07/11` 浅色主题 ~198，其余 39.9–70.5）、
  颜色数 1.77 万–9.09 万，远超空白图。
- **stable 口径**：暂停/面板/主题/搜索类 12 张/语（`01`、`03`–`13`）走 `capture_stable`——连续两次
  `screencapture -x -o -l <windowid>`（间隔 0.4 s）sha256 逐字节相同才记 `stable=yes (captures=2)`；
  播放类 2 张/语（`02_playing`、`02b_playing_later`）在 `script MARK 02_ready` 后单次抓拍
  （画面在动），日志记 `SHOT OK` 与 sha256。四语共 48 张 `stable=yes`、8 张播放单抓。
- **目检（转 JPEG 1600px）**：
  - `ja/04_magic_panel.png`：计划行 `1. [マーカー] マーカー「Intro」を 5s に追加`，provider 可用说明
    `オフラインのルールプランナー。データはこのマシンから出ません。決定的です`，不可用原因仍是后端
    英文（`openai-compat: remote endpoints are off by default …`，已在 `docs/I18N.md` 列出）；
  - `zh-Hans/04_magic_panel.png`：`1. [标记] 添加标记 "Intro"，位置 5s`、`离线规则规划器；数据不离开本机；结果确定`；
  - `ja/12_search_tags.png`：`トランスクリプト: whisper-cli が利用可能。キャッシュの…`、
    `タグ付け: cmd-tagger(…) が利用可能。…`（结构化 provider 名的本地化状态行）；
  - `zh-Hant/10_theme_amber.png`：琥珀主题 + 繁体界面（`媒体` → `媒體`、`搜尋`、`匯出` 等）正常；
  - 四语窗口均无豆腐块、无截断。
- 仍未覆盖（如实）：`onscreen-capture.sh` 的 full 镜头集合里**没有** Settings / MCP / 未保存确认
  面板的真窗口镜头（这三处四语只有离屏图 `docs/evidence/p2/i18n/shots/<lang>/`）；
  Search 面板真窗口由 `12/13` 覆盖（真实分析 provider）。issue 29 的「补齐剩余面板四语真窗口图」
  只剩这三块。

### 8.5 命令与退出码（本分支自检）

| 命令 | 退出码 | 记录 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app -p editroom-settings --all-targets -j 2 -- -D warnings` | 0 | 首轮 `manual_is_multiple_of` 修复后通过 |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -p editroom-settings -j 2` | 0 | app 133（原 126，+7）+ settings 13 / 3 / 19 / 4 / 1 |
| `scripts/api-snapshot.sh --check` | 0 | 已重生成（+9 行：`follow_language`/`LanguageFollow`/`resolve_system_lang_from`/`look_name_for`/`pub mod magic`/`ensure_magic_localized` 等） |
| `python3 scripts/dup-ledger.py --check` | 0 | `no unlisted duplicates, 1 ledger row(s) valid` |
| `CARGO_JOBS=2 scripts/e2e-i18n.sh`（评审修复后，干净提交 `d7118c5`，默认输出目录） | 0 | `e2e-i18n OK (36 offscreen shots)`；`e2e.log` 头部 `git HEAD: d7118c5…`、`uncommitted files: 0`；刷新 `shots/<lang>/*`（CJK 的 `06_magic` 现在显示本地化 provider 可用说明，`04/04b_settings` 随设置文件 stamp 重拍） |
| `scripts/gen-demo-media.sh` → `CARGO_JOBS=2 scripts/smoke.sh` | 0 | 新 worktree 缺 `.media/demo` 时 smoke 首轮 rc 5；生成后 `SMOKE OK: window rendered a non-blank frame` |
| `E2E_OUT_DIR=/Volumes/DataExt/tmp/i18n29-e2e-wave4 CARGO_JOBS=2 scripts/e2e-wave4.sh` | 0 | `e2e-wave4 OK: 106 script steps, 13 screenshots` |
| `bash -n scripts/linux-i18n-capture.sh` / `shellcheck scripts/linux-i18n-capture.sh` | 0 / 0 | |
| `COLIMA_HOME=/Volumes/DataExt/tmp/colima CARGO_JOBS=2 scripts/linux-i18n-capture.sh docs/evidence/p2/i18n/linux` | 0 | 干净树重跑 `verdict: NON-BLANK`（§8.3.1）；结束后 `colima stop` |
| `ONSCREEN_SHOTS=full ONSCREEN_LANG=<lang> CARGO_JOBS=2 scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen-full/<lang>`（四语） | 0 / 0 / 0 / 0 | 每语 `ONSCREEN-CAPTURE OK: 14 shots` |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app` | 见下 | §8.5.1 |

### 8.5.1 flake hunt

`scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app --log <log>`：
- 首次（`a7c17f9`）：退出码 0，`summary: runs=100 failed_runs=0` / `verdict: stable (exit 0)`
  （133 tests/round，2026-12-20 18:14:41 → 18:18:53 +0800）；日志 `docs/evidence/p2/i18n/flake-hunt-followup29.log`。
- 评审修复后重跑（`d7118c5`）：退出码 0，`summary: runs=100 failed_runs=0` / `verdict: stable (exit 0)`
  （133 tests/round，18:24:40 → 18:28:50 +0800）；日志 `docs/evidence/p2/i18n/flake-hunt-followup29-r2.log`。

### 8.6 未验证 / 风险（issue 29）

1. `app.language=system` 运行中跟随：只有注入 locale 列表的单测（不变→不触发；→ ja-JP 切换 +
   `CommandStates` 变化）；**没有物理切换 macOS 系统语言**（会改宿主系统设置，按纪律不做）。
2. Windows CJK 字体 fallback 仍无机器未验证；Linux 已验证（§8.3，`fonts-noto-cjk`）。
3. 译文由模型产出未经母语者校对（issue 28）。
4. Settings / MCP / 未保存确认面板的四语真窗口截图仍缺（只有离屏图）；Search 面板真窗口已补（§8.4）。
5. 后端自由文本未译，精确清单见 `docs/I18N.md`「未翻译」（Magic 不可用原因/`m.applied`/`m.error`、
   analysis reason/notes、导出与其它 crate 错误等）。


### 8.7 评审修复（独立评审 ACCEPT WITH CHANGES → 修复提交 `d7118c5`）

评审（`/Volumes/DataExt/tmp/review-wave5-i18n29.md`）无 P0/P1，4 条 P2 + 2 条可选 P3 已全部修复：

| 项 | 修复 |
| --- | --- |
| P2-1 日文 `MagicLinePlacedClip` 语义（`から … から` 读成结束时间） | `ja.rs` 改为 `"{} {} を {} に、{} から {} の長さで配置"`（起点 + 时长）；单测断言 `1s から 1.5s の長さで配置` |
| P2-2 英文 Grade 标签回归（Saturation→Saturate、Temperature→Temp） | 新增专用 key `MagicLineGradeSaturation` / `MagicLineGradeTemperature`（en `Saturation`/`Temperature`，zh 饱和度/色温，hant 飽和度/色溫，ja 彩度/色温）；`Key::ALL` 488 → **490**（新增 91 key）；检查器短标签 `Saturate`/`Temp` 不变；`magic.rs` 注释与单测同步（`Set Saturation of …` / `Set Temperature of …`、cursor 标签） |
| P2-3 `docs/I18N.md`「未翻译」夸大 provider Check 行 | 改正：`Key::MagicCheckConnectError`（`connectivity error for {}: {}`）四语已译；只有冒号后的 `{probe error}`（`resolved to no address`、`probe budget …`、`{address}: {io error}`）与 `settings.build` 的 `unavailable_reason` 是后端英文 |
| P2-4 日文 Zoom 句式 | 模式标签改 `ズームイン` / `ズームアウト` / `ズームイン・アウト`，模板 `"{} ×{}{}：{}"`（输出 `ズームイン ×2：clip …`）；单测断言 |
| P3 `zh_hant.rs` `MagicLineType` ASCII 引号 | 统一为 `輸入「{}」到標題 {}` |
| P3 `scripts/linux-i18n-capture.sh` 头注 | 写明「脚本不 stop colima；调用者收尾 `colima stop`」 |

- 修复后自检：`cargo fmt --all -- --check` 0、`cargo clippy -p editroom-app -p editroom-settings --all-targets -j 2 -- -D warnings` 0、
  `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` 0、
  `cargo test -p editroom-app -p editroom-settings -j 2` 0（app 133 + settings 13/3/19/4/1）、
  `scripts/api-snapshot.sh --check` 0（key 表不是公开项快照的逐条行，快照无变化）、
  `python3 scripts/dup-ledger.py --check` 0、`bash -n`/`shellcheck scripts/linux-i18n-capture.sh` 0、
  flake hunt ×100 见 §8.5.1。
- **上屏/Linux 证据是否受影响**：本次修改的字符串只出现在 Magic 计划预览行（Place 日语、Grade 的
  Saturation/Temperature、Zoom 日语、Type 繁体引号）与 Magic 面板的 plan 行；`onscreen-full` 的
  `04_magic_panel` 四语镜头由 `prompt add a marker at 0:05 Intro` 产生，计划步骤是 `AddMarker`
  （其标签与描述四语均未改），因此 **`onscreen-full` 56 张与 `linux/` 4 张无需重拍**；
  `e2e-i18n` 的离屏图已按干净提交 `d7118c5` 重跑刷新（见 §8.5）。
