# SETTINGS — 文件式行为开关（Owner 铁律）

> **铁律（2026-12-18）**：行为开关禁止用环境变量（进程启动才读、不重启不生效、界面上看不见）。
> 行为开关一律写进**设置文件**，由 Settings 面板的开关控制，读取时**热加载**（文件改了立即生效，不重启），界面上可见。
> 凭据（API key，如 `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` / 本地端点 key）不在此列：只读环境变量，永不写入设置文件、永不打印。

实现：`crates/editroom-settings`（`Settings::current()` / `load_from()` / `get` / `set` / `reset` / `snapshot`）。

## 文件位置

| 平台 | 路径 |
| --- | --- |
| macOS | `~/Library/Application Support/editroom/settings.json` |
| Linux | `$XDG_CONFIG_HOME/editroom/settings.json`（缺省 `~/.config/editroom/settings.json`） |
| Windows | `%APPDATA%\editroom\settings.json` |

- 缺失或空文件 = 全部默认值，读取**不会创建**文件；损坏的文件不会 panic、不会被覆盖，默认值生效并通过 `last_error()` 报告。
- 写入是原子的（同目录临时文件 + fsync + rename），保留本版本不认识的键（未知标量可在 `snapshot()` 看到，对象原样保留在文件里）。
- 热加载依据（修改时间, 大小）：外部改文件后下一次读取即生效；本进程写入直接更新缓存与 stamp。
- `EDITROOM_SETTINGS_PATH` 只用于**测试/CI 隔离**把设置文件指到别处（这是文件位置，不是行为开关）。

## 键表（`editroom_settings::keys`）

| 键 | 类型 | 默认 | Settings 面板控件 | 说明 / 替代的 env |
| --- | --- | --- | --- | --- |
| `magic.remoteEnabled` | bool | false | 开关「允许远端 AI」 | 允许 OpenAI/Anthropic 兼容 provider 访问远端端点；**替代 `EDITROOM_MAGIC_REMOTE`** |
| `magic.allowInsecureHttp` | bool | false | 开关「允许明文 HTTP」 | 非 loopback 明文 http 携带 key 需显式打开；替代 `EDITROOM_MAGIC_ALLOW_INSECURE_HTTP` |
| `magic.baseUrl` | string | `""` | 文本 | 兼容端点根 URL；空=各 provider 官方端点；loopback/私网为本地端点 |
| `magic.model` | string | `""` | 文本 | 模型名；空=provider 默认 |
| `magic.timeoutSeconds` | u64 | 120 | 数字 | 单次请求总时限（1..=600） |
| `magic.historyEnabled` | bool | true | 开关 | 记录提示词历史（只存文本，不含 key） |
| `mcp.allowDownload` | bool | false | 开关「允许 MCP 下载媒体」 | `download_media` 外网下载开关；关闭时工具报错说明。**MCP 客户端不可写**（`set_setting` 拒绝，P1-2 裁决）：只能由应用设置文件/Settings 面板改，热加载 |
| `mcp.port` | u64 | 47920 | 数字 | MCP 服务器监听端口（原版 `MCPServer.port`） |
| `analysis.whisperEnabled` | bool | true | 开关「使用本地转写」 | 关闭后转写不可用并标原因 |
| `analysis.whisperBin` | string | `""` | 文本 | whisper 兼容程序路径；空=在 PATH 探测 |
| `analysis.whisperModel` | string | `""` | 文本 | 模型路径；`whisperFlavor=ctranslate2` 时填 CTranslate2 模型目录（含 `model.bin`，经 `--model_directory` 传入，目录内容参与缓存键）；空=程序默认；模型不入库 |
| `analysis.whisperArgs` | string | `""` | 文本 | 额外参数（按空白切分，追加在 flavor 预设之后）；含 `{input}`/`{model}`/`{language}`/`{output_dir}`/`{output_base}` 占位符时作为完整模板替换预设（兼容旧 `EDITROOM_WHISPER_ARGS`） |
| `analysis.taggerCmd` | string | `""` | 文本 | 本地标签器程序；空=未配置 |
| `analysis.taggerArgs` | string | `""` | 文本 | 标签器额外参数（追加在默认模板之后）；含 `{input}`/`{duration}`/`{times}`/`{frames}` 占位符时作为完整模板替换默认模板。CLIP wrapper 支持 `--threshold`（内容，默认 0.20）与 `--attribute-threshold`（颜色/光线，默认 0.40）；`analysis.taggerUrl` 可指向 `scripts/analysis-clip-tagger-server.py`（仅回环） |
| `analysis.taggerUrl` | string | `""` | 文本 | 本地标签器 HTTP 端点（仅 loopback） |
| `analysis.taggerEnabled` | bool | true | 开关「使用本地标签器」 | 关闭后内容搜索降级为名称/转写并标原因 |
| `analysis.whisperFlavor` | string | `""` | 文本 | CLI 家族覆盖：`whisper-cpp`/`ctranslate2`/`openai`；空=按 `--help` 判定。`ctranslate2` 预设传 `--model_directory {model}`（whisper-ctranslate2 0.5.9 的 `--model` 只收模型名）；`openai` 预设传 `--model {model}`（只收名称，需在 `analysis.whisperArgs` 写完整模板） |
| `analysis.whisperLanguage` | string | `""` | 文本 | 默认语言码；空=自动检测（`-l auto`）；改语言会换缓存键 |
| `analysis.whisperTimeoutSecs` | f64 | 300 | 数字 | whisper 单次转写墙钟预算（秒）：含视频/容器抽音频（每 60 s 窗口前检查，超限报 "audio extraction timed out"）与 CLI 运行（拿剩余预算）；非有限正数或 >30 天回退默认 300 |
| `analysis.cacheDir` | string | `""` | 文本 | 转写/标签缓存目录；空=平台缓存目录 |
| `app.theme` | string | `dark` | `‹ value ›` 步进（Settings 面板）+ 文本可编辑 | 配色：`dark`（缺省，与原版 `AppTheme.saved ?? .dark` 一致）/ `system`（即原版 `auto`：按系统外观取 Light/Dark）/ `grey` / `amber` / `light`（原版 Appearance 的五档；键缺失或未知值时回退 `dark`，同原版）。五套调色板逐值移植自原版 `Theme.swift` 的 `Palette.dark/grey/amber/light`；Settings 面板切换下一帧即时生效，外部改文件热加载；`--script` 的 `ui.theme.{choice,resolved,system,background}` 可断言 |
| `app.audioScrubbing` | bool | false | 开关（工具栏 Audio + Settings） | 拖动播放头时出声（`editroom-audio::scrub` 80 ms 片段经默认输出设备；无设备时静默降级并记录） |
| `app.filmstrips` | bool | true | 开关（工具栏 Strip） | 片段胶片条显示 |
| `app.snapping` | bool | true | 开关（工具栏 Snap） | 拖动吸附 |
| `app.skimming` | bool | true | 开关（工具栏 Skim） | 悬停预览 |
| `app.playFromSkimmer` | bool | true | 开关（Settings 面板） | 滑移预览（skimming）时按空格从 skimmer 位置起播（缺省，与原版 `EditorModel.playFromSkimmerKey` 缺省 true 一致）；关闭则清 skim 并从播放头起播（原版 `engine.seek(to: playhead)`）；每次播放时热读取 `Settings::current()`；`--script hover` 语义不变。skim 移动时的 80 ms scrub 声由 `app.audioScrubbing` 开关控制（见上），与原版 `EditorModel.scrubSound(at:)` 一致（`!isPlaying` 时） |
| `app.language` | string | `system` | `‹ value ›` 步进（Settings 面板） | 界面语言：`system`（缺省，跟随系统偏好语言，经 `sys-locale` 读操作系统 locale 列表）/ `en`（English）/ `zh-Hans`（简体中文）/ `zh-Hant`（繁體中文，台湾用语）/ `ja`（日本語）；未知值回退 `en`；Settings 面板切换下一帧生效、外部改文件热加载；菜单栏 150 ms 轮询在语言变化时重建。**不是环境变量**。见 `docs/I18N.md` |
| `app.mediaLayout` | string | `thumbnails` | `‹ value (译文) ›` 步进（Settings 面板）+ 媒体面板头部按钮/右键菜单 | 媒体面板布局：`thumbnails`（缺省，缩略图网格，原版 `MediaLayout.thumbnails`）/ `list`（列表行：小缩略图 + 名称 + 时长/尺寸）；未知值回退 `thumbnails`；替代原版 `@AppStorage("mediaLayout")`（Owner 铁律：文件式开关）；媒体面板头部布局按钮与面板右键菜单 `View as ▸` 走同一条 `Settings::set` 写路径，外部改文件下一次渲染热加载 |
| `export.fcpxmlEnabled` | bool | false | 开关「FCPXML 时间线」 | 导出面板的格式菜单中显示 `FCPXML Timeline`（原版 `FCPXMLExporter.enabledKey = "fcpxmlExportEnabled"`，Settings › General）；默认关；热加载，面板重绘即取当前值。**不是环境变量** |

## 用法（crate 作者）

```rust
use editroom_settings::{Settings, keys};

let settings = Settings::current();          // 进程内单例，每次读取都热加载
if settings.bool(keys::magic::REMOTE_ENABLED) {
    // 只有设置文件打开开关时才允许访问远端
}
settings.set(keys::mcp::PORT, 47920u64)?;    // 原子写，立即生效；Settings 面板与 CLI 都走这里
```

凭据仍由调用方从环境变量读取（并脱敏）；不得写入设置文件。

## Settings 面板与热加载（Wave 3 路 A，已接入）


- `editroom-app` Settings 面板（标题栏 Settings 按钮）列出**全部 29 个键**（按 `magic.*` / `mcp.*` / `analysis.*` / `app.*` / `export.*` 分组，带 `docs/SETTINGS.md` 的说明）：
  - `bool` 键：ON/OFF 开关，点击即写 `Settings::set`（原子写文件）；
  - 界面语言由 `app.language` 选择（`system`/`en`/`zh-Hans`/`zh-Hant`/`ja`，`‹ ›` 步进）；面板文案、键说明、菜单与状态条按当前语言显示（见 `docs/I18N.md`）；
  - `string` / `u64` / `f64` 键：点击字段进入编辑，Enter 或 Save 按声明类型解析并写回 `Settings::set`；Reset 删除该键（回默认值）；`app.theme`、`app.language` 与 `app.mediaLayout` 额外提供 `‹ value (resolved/译文) ›` 步进控件（见下）；
  - 错误显示范围：设置文件本身的 `Corrupt` / `Unreadable`（`Settings::last_error()`）显示在面板头部；一次编辑的解析/写入错误（如 `mcp.port` 非数字、超范围、只读文件）写入**状态条**并记 stderr，不静默吞掉；LUT 字段的错误另显示在调色面板字段下方。面板不逐键保留错误文本；
  - 面板头部显示设置文件路径、`Settings::status`（missing/loaded/corrupt/unreadable）、`stamp`（`Stamp::value()`）与 `last_error()`；每个键显示来源 `[file]` / `[default]`（`Origin`）；
  - 凭据（`OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `EDITROOM_MAGIC_LOCAL_KEY`）**只检查环境变量是否存在（非空）**，显示「provided via environment variable (value hidden)」或「not set in the environment」；不保留、不显示、不写入值。
- 工具栏/菜单的 `app.*` 开关（Strip/Snap/Skim/Audio，即 `app.filmstrips` / `app.snapping` / `app.skimming` / `app.audioScrubbing`）改为读写设置文件（不再只在内存里）；每次渲染比较 `Settings::stamp()`，外部修改设置文件后无需重启即热加载到工具栏与 Settings 面板（Sticky Edges 无对应键，仍为会话内状态）。
- `app.theme` 调色板（原版 Settings › General › Appearance）：缺省 `dark`（与原版 `Theme.swift:52` `?? .dark` 一致；键缺失或未知值也回退 `dark`）；其余取值 `system` / `grey` / `amber` / `light`（`system` 对应原版 `auto`，按窗口的系统外观解析成 Dark 或 Light——原版同样读 `AppleInterfaceStyle`，这里用 GPUI `Window::appearance()`）。Settings 面板的 `app.theme` 行是 `‹ value (resolved) ›` 步进控件，点击即经 `settings_ui::cycle_theme` → `commit_text` 校验并 `Settings::set` 原子写文件；`Workspace::render` 每帧调用 `theme::sync_from_settings(window.appearance())`，所以面板切换、`setting-set`/`setting-external` 与外部直接改文件都在下一帧重绘全部界面（含时间线画布）。四套非 system 调色板是原版 `Theme.swift` `Palette.dark/grey/amber/light` 的逐值移植（含导出面板的 `sheet*` 字段；浅色主题下 ink 变黑、片段的选中边沿用 `text` 色——与原版 `Theme.NS.selection` 一致）；当前生效值见 `ui.theme.*` 快照。
- 热加载验证由 `--script` 覆盖（`scripts/e2e-wave3.sh`）：`setting-toggle` / `setting-set` / `setting-reset` 走与面板相同的 `Settings::set` 路径；`setting-external <key> <value>` 直接写 JSON 文件（绕过 `Settings::set`），随后 `assert ui.settings.values.*` 与 `ui.*` 证明下一次读取已热加载。`--script` 的 `assert` 自动合并 `ui.*`（Workspace 的 UI/设置快照）。
- Magic provider 行：Settings 面板修改 `magic.baseUrl` / `magic.model` / `magic.remoteEnabled` / `magic.allowInsecureHttp` 后，`ProviderSettings::from_env()` 在下一帧重算（按 `Settings::stamp()` 缓存，旧 `provider_check` 结果在 `magic.*` 变化时清空），Magic 面板显示「本地规则 / 远程」provider 状态；每行 Check 按钮校验配置（`ProviderSettings::build`），对本地端点（loopback/私网）遍历解析到的全部地址做短超时 TCP 连通性探测并显示错误（在后台线程执行，不阻塞 UI），远程端点只校验配置不主动发起请求；凭据仍只读 env。
- 迁移状态（2026-12-18，含 Wave 3 路 A 接入）：
  - `editroom-magic`：已迁移——`remote_enabled`/`allow_insecure_http`/`base_url`/`model`/`timeoutSeconds`/`historyEnabled` 全部读设置文件（热加载）；凭据（`OPENAI_API_KEY`/`ANTHROPIC_API_KEY`/`EDITROOM_MAGIC_LOCAL_KEY`）仍只读 env；纯路径/参数类旧 env（`EDITROOM_MAGIC_BASE_URL`/`MODEL`/`TIMEOUT` 等）仅在设置键为默认值时作配置回退。
  - `editroom-analysis`：已迁移——`AnalysisConfig::load()` 改读设置文件（`analysis.whisperEnabled`/`taggerEnabled` 开关只认设置文件，无 env 开关；路径/命令值设置优先、缺省才回退旧 `EDITROOM_*` 变量）；含 5 个新增 `analysis.*` 键；`whisperArgs`/`taggerArgs` 含占位符时作为完整模板替换预设（见键表）。
  - `editroom-mcp`：已迁移——`mcp.allowDownload`/`mcp.port` 读本设置文件（热加载）；`--port` 缺省取 `mcp.port`；MCP 工具 `get_settings` 只读回显这两个键，`set_setting` 白名单**只允许写 `mcp.port`**（`mcp.allowDownload` 被拒绝，见评审 P1-2：MCP 客户端不能自己打开下载闸门；该键只能由设置文件/Settings 面板改）。`download_media` 已接入：`mcp.allowDownload=false` 时拒绝并提示；开启后仅 https 或 loopback http，手动跟随 ≤5 次重定向且每跳重校验（https 指向 loopback/私有/链路本地/唯一本地地址或解析到这些地址一律拒绝，防 SSRF/明文降级）；落盘到项目/`--save` 旁的 `Downloaded Music/` 并写 `Sources.txt`（符号链接/非普通文件拒绝、字段控制字符清洗、导入成功后才写、失败回滚；无 env 开关；冒烟用回环 HTTP/IPv6 服务器验证设置文件关→开→关热加载与拒绝）。
  - `editroom-app`：已接入 Settings 面板与工具栏开关（见上）；`app.audioScrubbing` 已接音频 scrub 播放路径（`editroom-audio::scrub` 的 80 ms 片段；解码在 UI 线程但按 40 ms 最小间隔节流/合并；开关关闭时关闭输出流；无 F32 输出设备时静默降级，原因记录在 stderr 与 `audio_scrub.status`，不失败编辑）。Wave 4：搜索面板改走 `editroom-analysis` 的真实 provider——`AnalysisConfig::load()`（`analysis.whisper*` / `analysis.tagger*` / `analysis.cacheDir`）在后台线程按库签名 + 设置文件 stamp 构建索引（库或设置变化即重建、重新读 provider），先纳入磁盘缓存（`TranscriptStore`/`TagStore`），再对缺项跑 whisper CLI 与本地标签器；降级原因（`tagger_status` / `transcript_status`）、后台进度（`analyzed/total`）与逐素材失败说明（`notes`）显示在 Search 面板，`--script` 快照 `search.*` 可断言。**取消（issue 15）**：搜索与字幕 worker 的 job 各持一个 `editroom_analysis::CancelToken`，重建索引、重置/切换项目、关闭 app（`EditorBackend::shutdown`）或字幕 job 被替换时丢弃 job 即触发 token；正在跑的 whisper/tagger 子进程在 5 ms 轮询内被杀（Unix 杀整个进程组 `kill -KILL -- -<pgid>`、Windows `taskkill /PID <pid> /T /F`，与超时同一 helper），不再等 `analysis.whisperTimeoutSecs`（缺省 300 s）；loopback HTTP tagger 的读循环每 50 ms 检查 token 并按总 `timeout` 预算计时，取消立即返回 `Cancelled`。被取消的素材不写缓存、不产生失败 note。限制：reader 线程不 join（与超时路径相同，逃出进程组的孙进程/继承的管道可让其驻留）；未观察 token 的自定义 provider 仍可能在取消后完成并写缓存。

## 未验证

- 音频 scrubbing 的**可听性**未通过耳听或电平表验证：只验证到输出流打开、片段构建并送入流；无输出设备环境只验证了降级路径（静默 + 状态记录）。
- skim 出声（issue 16）：与播放头 scrubbing 共用同一个 `ScrubAudio` 输出流与 40 ms 节流（`should_play_scrub`），只在 `app.audioScrubbing` 开时由 `content.rs::hover_lanes_skim` 调 `Backend::scrub_audio`，skim 清除/离开/起播/seek 时 `stop_scrub`；可听性同样未耳听验证，单测覆盖调用、节流与停止。
- 真实上屏窗口截图未补：`docs/evidence/p2/wave3-ui/shots/` 的 8 张是离屏 `render_to_image` 渲染；真实窗口截屏依赖屏幕录制权限（E 路范围）。
- `app.theme`：五套调色板在离屏 E2E（`docs/evidence/p2/wave4-ui/e2e/shots/01..04_theme_*.png`，断言 `ui.theme.{background,panel,text}` 每档取值）与真窗口 `screencapture`（`docs/evidence/p2/wave4-ui/onscreen/07..11_theme_*.png`）里核对；缺省 `dark`（真窗口默认镜头为深色），本机系统外观为 Light，`system` 解析为 Light（真窗口 `07_theme_system.png` 与 `11_theme_light.png` sha256 相同，`08/09/10` 各不同）。**未验证**：运行中切换系统 Dark↔Light 时 `system` 的实时跟随（只验证启动时按 `window.appearance()` 解析）。原版是 SwiftUI/AppKit 原生控件（菜单、弹窗、滚动条），我们的整个窗口都是自绘，原生菜单栏仍由系统按系统外观绘制（不随 `app.theme` 变），这是与原版的差异。
- 搜索面板真实 provider：本机实跑 CLIP ViT-B/32（`mountain`→`slideshow.mp4` 标签命中）与 whisper.cpp base.en（`quick brown`→`speech_en.wav` 转写命中），见 `docs/evidence/p2/wave4-ui/e2e/e2e.log` 与 `onscreen/12,13_*.png`；`analysis.taggerUrl`（loopback HTTP）在 app 里未实跑（同一 `ExternalCmdTagger` 代码路径，分析路的契约测试覆盖）。
