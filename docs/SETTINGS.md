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
| `mcp.allowDownload` | bool | false | 开关「允许 MCP 下载媒体」 | `download_media` 外网下载开关；关闭时工具报错说明 |
| `mcp.port` | u64 | 47920 | 数字 | MCP 服务器监听端口（原版 `MCPServer.port`） |
| `analysis.whisperEnabled` | bool | true | 开关「使用本地转写」 | 关闭后转写不可用并标原因 |
| `analysis.whisperBin` | string | `""` | 文本 | whisper 兼容程序路径；空=在 PATH 探测 |
| `analysis.whisperModel` | string | `""` | 文本 | 模型路径；空=程序默认；模型不入库 |
| `analysis.whisperArgs` | string | `""` | 文本 | 额外参数（按空白切分） |
| `analysis.taggerCmd` | string | `""` | 文本 | 本地标签器程序；空=未配置 |
| `analysis.taggerArgs` | string | `""` | 文本 | 标签器额外参数 |
| `analysis.taggerUrl` | string | `""` | 文本 | 本地标签器 HTTP 端点（仅 loopback） |
| `analysis.taggerEnabled` | bool | true | 开关「使用本地标签器」 | 关闭后内容搜索降级为名称/转写并标原因 |
| `analysis.whisperFlavor` | string | `""` | 文本 | CLI 家族覆盖：`whisper-cpp`/`ctranslate2`/`openai`；空=按 `--help` 判定 |
| `analysis.whisperLanguage` | string | `""` | 文本 | 默认语言码；空=自动检测 |
| `analysis.whisperTimeoutSecs` | f64 | 300 | 数字 | whisper 单次调用超时（秒） |
| `analysis.cacheDir` | string | `""` | 文本 | 转写/标签缓存目录；空=平台缓存目录 |
| `app.theme` | string | `system` | 文本（可编辑） | `system` / `dark` / `light`（颜色主题切换不属本轮范围，值可读可写） |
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
  - `string` / `u64` / `f64` 键：点击字段进入编辑，Enter 或 Save 按声明类型解析并写回 `Settings::set`；解析/写入错误（如 `mcp.port` 非数字、文件损坏）显示在面板与状态条，不静默吞掉；Reset 删除该键（回默认值）；
  - 面板头部显示设置文件路径、`Settings::status`（missing/loaded/corrupt/unreadable）、`stamp`（`Stamp::value()`）与 `last_error()`；每个键显示来源 `[file]` / `[default]`（`Origin`）；
  - 凭据（`OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `EDITROOM_MAGIC_LOCAL_KEY`）只显示「provided via environment variable (value hidden)」或「not set」，**不读取、不显示、不写入**值。
- 工具栏/菜单的 `app.*` 开关（Strip/Snap/Skim/Audio，即 `app.filmstrips` / `app.snapping` / `app.skimming` / `app.audioScrubbing`）改为读写设置文件（不再只在内存里）；每次渲染比较 `Settings::stamp()`，外部修改设置文件后无需重启即热加载到工具栏与 Settings 面板（Sticky Edges 无对应键，仍为会话内状态）。
- 热加载验证由 `--script` 覆盖（`scripts/e2e-wave3.sh`）：`setting-toggle` / `setting-set` / `setting-reset` 走与面板相同的 `Settings::set` 路径；`setting-external <key> <value>` 直接写 JSON 文件（绕过 `Settings::set`），随后 `assert ui.settings.values.*` 与 `ui.*` 证明下一次读取已热加载。`--script` 的 `assert` 自动合并 `ui.*`（Workspace 的 UI/设置快照）。
- Magic provider 行：Settings 面板修改 `magic.baseUrl` / `magic.model` / `magic.remoteEnabled` / `magic.allowInsecureHttp` 后，`ProviderSettings::from_env()` 在下一帧重算（按 `Settings::stamp()` 缓存），Magic 面板显示「本地规则 / 远程」provider 状态；每行 Check 按钮校验配置（`ProviderSettings::build`），对本地端点（loopback/私网）做 TCP 连通性探测并显示错误，远程端点只校验配置不主动发起请求；凭据仍只读 env。
- 迁移状态（2026-12-18，含 Wave 3 路 A 接入）：
  - `editroom-magic`：已迁移——`remote_enabled`/`allow_insecure_http`/`base_url`/`model`/`timeoutSeconds`/`historyEnabled` 全部读设置文件（热加载）；凭据仍只读 env。
  - `editroom-analysis`：已迁移——`AnalysisConfig::load()` 改读设置文件（开关只认设置文件；路径/命令值设置优先、缺省才回退旧 `EDITROOM_*` 变量）；5 个新增 `analysis.*` 键。
  - `editroom-mcp`：已迁移——`mcp.allowDownload`/`mcp.port` 读设置文件（热加载）；`get_settings` / `set_setting` 工具。`download_media` 工具本身仍待路 C。
  - `editroom-app`：已接入 Settings 面板与工具栏开关（见上）；`app.audioScrubbing` 已接音频 scrub 播放路径（无输出设备时静默降级并记录 `audio_scrub.status`，不打印/不失败编辑）。
