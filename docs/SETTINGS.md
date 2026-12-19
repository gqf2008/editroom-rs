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
| `app.theme` | string | `system` | 文本（可编辑） | `system` / `light` / `dark` / `grey` / `amber`（主题切换未实现，本构建仅一套调色板；值可读可写） |
| `app.audioScrubbing` | bool | false | 开关（工具栏 Audio + Settings） | 拖动播放头时出声（`editroom-audio::scrub` 80 ms 片段经默认输出设备；无设备时静默降级并记录） |
| `app.filmstrips` | bool | true | 开关（工具栏 Strip） | 片段胶片条显示 |
| `app.snapping` | bool | true | 开关（工具栏 Snap） | 拖动吸附 |
| `app.skimming` | bool | true | 开关（工具栏 Skim） | 悬停预览 |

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


- `editroom-app` Settings 面板（标题栏 Settings 按钮）列出**全部 25 个键**（按 `magic.*` / `mcp.*` / `analysis.*` / `app.*` 分组，带 `docs/SETTINGS.md` 的说明）：
  - `bool` 键：ON/OFF 开关，点击即写 `Settings::set`（原子写文件）；
  - `string` / `u64` / `f64` 键：点击字段进入编辑，Enter 或 Save 按声明类型解析并写回 `Settings::set`；Reset 删除该键（回默认值）；
  - 错误显示范围：设置文件本身的 `Corrupt` / `Unreadable`（`Settings::last_error()`）显示在面板头部；一次编辑的解析/写入错误（如 `mcp.port` 非数字、超范围、只读文件）写入**状态条**并记 stderr，不静默吞掉；LUT 字段的错误另显示在调色面板字段下方。面板不逐键保留错误文本；
  - 面板头部显示设置文件路径、`Settings::status`（missing/loaded/corrupt/unreadable）、`stamp`（`Stamp::value()`）与 `last_error()`；每个键显示来源 `[file]` / `[default]`（`Origin`）；
  - 凭据（`OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `EDITROOM_MAGIC_LOCAL_KEY`）**只检查环境变量是否存在（非空）**，显示「provided via environment variable (value hidden)」或「not set in the environment」；不保留、不显示、不写入值。
- 工具栏/菜单的 `app.*` 开关（Strip/Snap/Skim/Audio，即 `app.filmstrips` / `app.snapping` / `app.skimming` / `app.audioScrubbing`）改为读写设置文件（不再只在内存里）；每次渲染比较 `Settings::stamp()`，外部修改设置文件后无需重启即热加载到工具栏与 Settings 面板（Sticky Edges 无对应键，仍为会话内状态）。`app.theme` 的合法取值为 `system` / `light` / `dark` / `grey` / `amber`（与 `keys.rs` 文档一致）；本构建只有 Editroom Dark 一套调色板，主题切换不生效。
- 热加载验证由 `--script` 覆盖（`scripts/e2e-wave3.sh`）：`setting-toggle` / `setting-set` / `setting-reset` 走与面板相同的 `Settings::set` 路径；`setting-external <key> <value>` 直接写 JSON 文件（绕过 `Settings::set`），随后 `assert ui.settings.values.*` 与 `ui.*` 证明下一次读取已热加载。`--script` 的 `assert` 自动合并 `ui.*`（Workspace 的 UI/设置快照）。
- Magic provider 行：Settings 面板修改 `magic.baseUrl` / `magic.model` / `magic.remoteEnabled` / `magic.allowInsecureHttp` 后，`ProviderSettings::from_env()` 在下一帧重算（按 `Settings::stamp()` 缓存，旧 `provider_check` 结果在 `magic.*` 变化时清空），Magic 面板显示「本地规则 / 远程」provider 状态；每行 Check 按钮校验配置（`ProviderSettings::build`），对本地端点（loopback/私网）遍历解析到的全部地址做短超时 TCP 连通性探测并显示错误（在后台线程执行，不阻塞 UI），远程端点只校验配置不主动发起请求；凭据仍只读 env。
- 迁移状态（2026-12-18，含 Wave 3 路 A 接入）：
  - `editroom-magic`：已迁移——`remote_enabled`/`allow_insecure_http`/`base_url`/`model`/`timeoutSeconds`/`historyEnabled` 全部读设置文件（热加载）；凭据（`OPENAI_API_KEY`/`ANTHROPIC_API_KEY`/`EDITROOM_MAGIC_LOCAL_KEY`）仍只读 env；纯路径/参数类旧 env（`EDITROOM_MAGIC_BASE_URL`/`MODEL`/`TIMEOUT` 等）仅在设置键为默认值时作配置回退。
  - `editroom-analysis`：已迁移——`AnalysisConfig::load()` 改读设置文件（`analysis.whisperEnabled`/`taggerEnabled` 开关只认设置文件，无 env 开关；路径/命令值设置优先、缺省才回退旧 `EDITROOM_*` 变量）；含 5 个新增 `analysis.*` 键；`whisperArgs`/`taggerArgs` 含占位符时作为完整模板替换预设（见键表）。
  - `editroom-mcp`：已迁移——`mcp.allowDownload`/`mcp.port` 读本设置文件（热加载）；`--port` 缺省取 `mcp.port`；`get_settings` 只读回显这两个键，`set_setting` 白名单**只允许写 `mcp.port`**（`mcp.allowDownload` 被拒绝，MCP 客户端不能自己打开下载闸门，只能由设置文件/Settings 面板改）。`download_media` 已接入：开关关闭时拒绝并提示；开启后仅 https 或 loopback http，重定向逐跳重校验，落盘到项目旁的 `Downloaded Music/`。
  - `editroom-app`：已接入 Settings 面板与工具栏开关（见上）；`app.audioScrubbing` 已接音频 scrub 播放路径（`editroom-audio::scrub` 的 80 ms 片段；解码在 UI 线程但按 40 ms 最小间隔节流/合并；开关关闭时关闭输出流；无 F32 输出设备时静默降级，原因记录在 stderr 与 `audio_scrub.status`，不失败编辑）。

## 未验证

- 音频 scrubbing 的**可听性**未通过耳听或电平表验证：只验证到输出流打开、片段构建并送入流；无输出设备环境只验证了降级路径（静默 + 状态记录）。
- 真实上屏窗口截图未补：`docs/evidence/p2/wave3-ui/shots/` 的 8 张是离屏 `render_to_image` 渲染；真实窗口截屏依赖屏幕录制权限（E 路范围）。
- `app.theme` 只有值可读可写，主题调色板切换未实现（本构建仅 Editroom Dark）。
