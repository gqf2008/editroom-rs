# i18n 交付报告（zh-Hans / zh-Hant / ja / en）

> 分支：`team/i18n`（worktree `.worktrees/i18n`，基线 `main` `9f1800c`）
> 证据生成时间：2026-12-20（+0800）；机器：macOS arm64（Darwin 27.2.0），宿主系统首选语言
> `zh-Hans-CN`。会话状态：**未锁屏**（`e2e.log` 的 `lock state: unlocked`）。
> **证据出处**：离屏证据在收尾修复提交 `71f5907` 的干净工作树上重跑（`e2e.log` 头部：
> `git HEAD: 71f5907…`、`uncommitted files: 0`）；真窗口截图在解锁会话里分四次运行
> （`capture.log` 头部依次为 `HEAD 447ff79 / da9be65 / 8839c23 / 213ed4f`、`uncommitted=0`、
> `session=unlocked`）；证据文件本身在随后的提交里入库。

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
