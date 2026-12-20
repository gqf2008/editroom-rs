# i18n 回填建议（给 Leader；本分支未改 FULL-PARITY / issues / decisions / review）

## 建议的 `docs/FULL-PARITY.md` 行

放在「界面与平台 / UI 文字」附近（或工作流表新增一行）：

```markdown
| i18n（界面四语） | editroom-app：`zh-Hans` / `zh-Hant`（台湾用语）/ `ja` / `en`；`app.language`（设置文件，`system` 跟随系统偏好语言，经 `sys-locale` 只读系统 locale）；399/399 条 UI 文案（`i18n::Key::ALL`，四语穷尽 match + 占位符/单复数测试）；菜单/59 条命令标题按命令 id 映射、动态 Add/Remove Captions 用结构化状态；26 条 settings key doc 在 app 层映射；CJK `FontFallbacks`、`label_tracked` 跳过 CJK、日文标签列加宽、Settings doc 换行、Magic 面板可滚动；三处英文文本逻辑改结构化（toggle_chip is_audio / status_hold / captions_removing）；证据 `p2/i18n/`（四语各 9 张离屏截图 + e2e.log） | ☑（待合并） |
```

逐项清单建议（可放「界面」或「国际化」小节）：

```markdown
## 国际化（i18n；`docs/I18N.md`）
- [x] `app.language` 设置键（`system`/`en`/`zh-Hans`/`zh-Hant`/`ja`，默认 `system`；Settings 面板步进、文件热加载、非法值拒绝、非环境变量）；`sys-locale = "=0.3.2"`（已在 Cargo.lock，MIT OR Apache-2.0；`editroom-app` 保持 `#![forbid(unsafe_code)]`）
- [x] 纯函数系统语言解析（`zh-Hans*`/`zh-CN`/`zh-SG`/裸 `zh`→ZhHans；`zh-Hant*`/`zh-TW`/`zh-HK`/`zh-MO`→ZhHant；`ja*`→Ja；`en*`→En；其余→En）
- [x] 翻译表 `enum Key`（399 key，`Key::ALL`）+ 四语穷尽 `match`；占位符 `{}`/精度说明符四语一致；英文单复数成对 key（`tr_plural`）
- [x] app 渲染路径全量文案：标题栏/库/预览/检查器 8 section/时间线/导出面板/对话框/未保存确认/状态 toast/四个侧面板/26 条 key doc/菜单 5 名 + 59 条命令 + 动态 Captions
- [x] 字体与排版：按语言 CJK `FontFallbacks`（PingFang SC/TC、Hiragino Sans、Noto CJK）；`label_tracked` 非 ASCII 跳过；日文检查器/导出标签列加宽；Settings doc 换行；Magic 面板纵向滚动；四语离屏截图核对无豆腐块/无截断（证据 `p2/i18n/shots/`）
- [x] E2E：`scripts/e2e-i18n.sh`（四语 `setting-set app.language` + 快照断言 + 36/36 张离屏截图；`setting-external` 热加载）；旧 `e2e-wave3/4/p2` 固定 `app.language=en`
- [x] 真窗口四语截图：`scripts/onscreen-capture.sh` 支持 `ONSCREEN_LANG`（en|zh-Hans|zh-Hant|ja，默认 en）；解锁会话下 `ONSCREEN_SHOTS=core` 四语各 6 镜头（24 张 2940×1846 PNG，13.77 MiB，见 `docs/evidence/p2/i18n/onscreen/<lang>/` + `capture.log`，YAVG 39.6–59.8 非空白）
- [ ] 未做：后端 crate 状态/错误文本与 Magic 计划预览行仍英文（见 `docs/I18N.md`「未翻译」）；译文未经母语者人工校对；全量 14 镜头四语上屏与 Settings/Search/MCP/未保存面板上屏（目前只有 core 6 镜头上屏、面板为离屏图）；Linux/Windows 字体 fallback 未真机验证；`system` 运行中跟随系统语言切换未验证
```

## 建议的 issue 草稿（`docs/issues/`，无 tracker 期间）

建议新建 `docs/issues/` 草稿（文件名按仓库现有编号续接；若已有同题可合并）：

```markdown
# 四语全量上屏镜头 + 系统语言实时跟随 + Linux/Windows CJK 字体验证

- 背景：i18n（`docs/I18N.md`）已有四语离屏图（36 张 + 热加载）与解锁会话里补拍的四语真窗口
  核心 6 镜头（`docs/evidence/p2/i18n/onscreen/<lang>/`，24 张）；尚未在真窗口补拍全量镜头
  （`06_export_crop`、`07..11_theme_*`、`12/13_search_*`）以及 Settings/Search/MCP/未保存确认
  面板，也未跑带真实分析 provider 的上屏 Search 镜头。
- 期望：用 `ONSCREEN_LANG=<lang> ONSCREEN_SHOTS=all scripts/onscreen-capture.sh` 对四语补拍
  全量镜头（或为面板补专门的 `mark` 镜头）；在 Linux（`fonts-noto-cjk`）与 Windows 各验证一次
  CJK fallback；验证运行中切换系统语言时 `app.language=system` 的重新解析（当前只在设置文件
  stamp 变化/重启时同步）。
- 验收：四语全量真窗口 PNG 无豆腐块/无截断；Linux/Windows 至少各一张 CJK 截图；跟随切换有
  `ui.i18n.language` 断言。
- 相关：分支 `team/i18n`、`docs/I18N.md`、`docs/evidence/p2/i18n/REPORT.md`
```

可选 issue（翻译校对）：

```markdown
# 四语译文母语者校对
- 背景：`crates/editroom-app/src/i18n/{en,zh_hans,zh_hant,ja}.rs` 由模型按 `docs/I18N.md`
  术语表产出，未经母语者校对。
- 期望：日文与繁体（台湾用语）各一轮母语者审校；保留占位符个数/说明符与英文一致。
- 验收：`cargo test -p editroom-app i18n` 全绿；校对记录写入 `docs/I18N.md`。
```

## 建议写入 `docs/decisions.md` 的 D-018 文字

```markdown
## D-018 · 2026-12-20 · 国际化：`app.language` 文件开关 + app 层翻译表 + sys-locale

- **背景**：复刻需要简体中文 / 繁体中文（台湾用语）/ 日文 / 英文四语界面。Owner 铁律：
  行为开关禁止环境变量，一律写设置文件并热加载、界面可见。
- **选项**：
  - (a) 引入运行时 i18n 框架（fluent/gettext 等）与按语言资源文件；
  - (b) 在 `editroom-app` 内建 `enum Key` + 四语穷尽 `match`，`app.language` 走
    `editroom-settings`；系统语言解析用已在 `Cargo.lock` 的 `sys-locale = "=0.3.2"`；
    原版 `editroom-editor` 命令表与 `editroom-settings::Key.doc` 保持英文不动，app 层按
    command id / key 名映射；
  - (c) 改 `editroom-editor` 命令表与 `editroom-settings` 公开结构加入本地化字段。
- **结论**：(b)，并做三处结构化改造（`toggle_chip(..., is_audio)`、
  `UiState::status_hold`、`Backend::captions_removing`）取代英文文本判断。
- **理由**：不新增运行时依赖/资源加载器，翻译缺失由编译器保证（穷尽 match）+ 测试保证
  占位符/覆盖；保持 editor/settings crate 的 GUI-free 与公开 API 契约（只新增一个
  `app.language` 键与 app 侧 `i18n` 模块，API 快照已按流程重生成）；`sys-locale` 已在
  `Cargo.lock`（MIT OR Apache-2.0，无新下载，unsafe 封装在依赖内部，app 保持
  `forbid(unsafe_code)`）；`system` 只读 OS 偏好语言、不是行为开关。
- **代价 / 未验证**：译文由模型产出未经母语者校对；后端错误/状态串与 Magic 计划行保持
  英文；CJK fallback 只在 macOS 实测；真上屏四语截图待解锁会话（issue）。
```

## issue 29 子项状态（分支 `team/i18n-followup29`，2026-12-20；给 Leader 回填 `docs/issues/README.md`）

建议把 issue 29 拆成以下状态（本分支只改代码/证据/本文档，不改 `docs/issues/README.md`）：

- **(a) 后端结构化文本本地化 —— 关键子集已完成，剩余自由文本已逐类列明**：
  - Magic 计划预览行：app 层 `i18n::magic`（`describe` / `edit_label` / `describe_plan`）对
    `MagicEdit` 全部 25 个变体穷尽 `match`（新增变体编译失败），四语；Magic 面板 `m.lines` 改用它，
    `editroom_magic::describe_edit` 不改（CLI/MCP/日志仍英文）；语言切换时 `ensure_magic_localized`
    重算计划行与摘要。新增 91 个 key（`Key::ALL` 399 → 490；含评审 P2-2 的 Magic Grade
    `MagicLineGradeSaturation` / `MagicLineGradeTemperature`）。
  - Magic provider 行的**可用说明**按结构化 provider 名（`local`/`openai-compat`/`anthropic-compat`/
    `apple-local`）本地化；**不可用原因**是后端自由文本，保留英文并在 `docs/I18N.md`「未翻译」列出
    精确句式（`provider.rs:653-727` 5 种 + URL 校验/`apple-local`）。
  - Search 面板 `Transcription:` / `Tagging:` 的值改为按结构化 `ProviderStatus { provider, available,
    reason }` 在 UI 侧组成并本地化（`SearchMsg::Index` 带结构化状态，不再传预拼英文串）；provider
    `reason`（whisper_cli.rs:353-395 / tags.rs:790-803）、`Analysis note`、降级 reason 与导出/其它
    crate 错误保留英文，逐类列在 `docs/I18N.md`「未翻译」。
- **(c) `app.language=system` 运行中跟随 —— 已实现 + 单测；真实切系统语言未物理验证**：
  `main.rs` 150 ms 轮询每 20 拍（3 s）用 `i18n::follow_language(choice, current, &system_locales())`
  （纯函数；`system` 走 `resolve_system_lang_from(locales)`）判断变化，`Switch(lang)` 时
  `set_current` + `cx.refresh_windows()`，菜单靠 `CommandStates.lang` 下一拍重建；`Unchanged` 不触发。
  单测：`i18n::tests::system_language_follow_resolves_injected_locales_and_detects_changes`、
  `main::tests::system_language_follow_switches_and_moves_the_menu_state`。
- **(b) Linux CJK 字体回退 —— 已验证（colima 容器 + Xvfb + fonts-noto-cjk）**：
  `scripts/linux-i18n-capture.sh` 对 `en`/`zh-Hans`/`zh-Hant`/`ja` 各用独立隔离设置文件启动真实
  `editroom-app --new`，`import -window <id>` 抓真窗口、非空白校验；证据
  `docs/evidence/p2/i18n/linux/`（4 张 PNG + 日志，细节与结果见 `docs/evidence/p2/i18n/REPORT.md`）。
  **Windows 仍无机器 —— 保留待办。**
- **(d) 四语全量上屏截图 —— 已完成 14 镜头 × 4 语 = 56 张真窗口 PNG**（解锁会话，干净树
  `HEAD 77aad20`，`uncommitted` 见 REPORT §8.4）：`ONSCREEN_SHOTS=full ONSCREEN_LANG=<lang>
  CARGO_JOBS=2 scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen-full/<lang>` 四语各
  退出码 0，`ONSCREEN-CAPTURE OK: 14 shots`；12/14 每语 `stable=yes`（播放 2 张单抓），YAVG
  39.9–198.4；目检日文 Magic 计划行（`1. [マーカー] マーカー「Intro」を 5s に追加`）、日文
  Search 状态行（`whisper-cli が利用可能…`、`cmd-tagger(…) が利用可能…`）、繁体琥珀主题无豆腐块。
  **仍缺**：`onscreen-capture.sh` 的 full 镜头集不含 Settings / MCP / 未保存确认面板的真窗口
  镜头（这三处四语只有离屏图 `shots/<lang>/`）——issue 29 的「补齐剩余面板四语真窗口图」只剩这
  三块；其余子项（(a)(b)(c) 与 14 镜头）见上。
