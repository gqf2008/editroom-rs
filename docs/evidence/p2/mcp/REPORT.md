# MCP 服务器、stdio 桥与工具集 — 证据与对照报告（P2 / mcp-parity）

> 范围：新 crate `crates/editroom-mcp`（lib + `editroom-mcp` 二进制）、根 `Cargo.toml` members 追加、
> `scripts/mcp-smoke.sh` / `scripts/mcp-smoke.py`、`docs/evidence/p2/mcp/**`、重生成的 `docs/api/PUBLIC-API.md`。
> 不改动其他 crate 源码：全部编辑走 `editroom_editor::Editor` / `editroom_project::Project` 现有公开 API。
> 原版只读参照：`/Volumes/DataExt/GitHub/Editroom`（`MCP/MCPServer.swift`、`MCPTools.swift`、`MCPBridge.swift`、`MCP/ContactSheet.swift`）。

## 1. 交付摘要

| 项 | 内容 |
| --- | --- |
| 新 crate | `crates/editroom-mcp`（lib + bin `editroom-mcp`），加入根 `Cargo.toml` members |
| 新增依赖 | 0 个新 crate：`editroom-editor` / `editroom-project`（workspace path）、`serde_json = "=1.0.157"`、`uuid = "=1.29.3"`（均已存在于 `Cargo.lock`，MIT OR Apache-2.0；零新增供应链） |
| HTTP | `editroom-mcp --http <project.room\|new> [--port 47920] [--save <path>]`：绑 `127.0.0.1`，HTTP/1.1 + JSON-RPC 2.0，MCP Streamable HTTP 的 `initialize`、`notifications/initialized`、`ping`、`tools/list`、`tools/call`，以及 `resources/list`、`resources/templates/list`、`prompts/list`（空表，同原版） |
| stdio | `editroom-mcp --stdio [--open <project.room\|new>] [--save <path>]`：MCP stdio 传输的换行分隔 JSON（每行一条 JSON-RPC），与 HTTP 共用同一套 handler；`open_project` 可在运行中切换工程 |
| 工具 | `tools/list` 共 **56** 个定义（含 4 个原版名别名），其中 **43** 个可实际执行、**13** 个定义（9 个规范工具名）按任务要求显式返回 `unsupported` 并注明原因 |
| 并发 | 单一 worker 线程独占 `Editor`，工具调用串行；排队超过 `busy_timeout`（默认 15 s，同原版 toolWait）的调用被取消且不执行，回复 `isError: true` 的 busy 文本（同原版语义：什么都没改） |
| 证据日志 | `docs/evidence/p2/mcp/mcp.log`（129 项外部客户端断言，重跑逐字节一致）；门禁日志 `docs/evidence/p2/mcp/gates/` |
| 单元/集成测试 | 41 个测试（29 lib 单测 + flow 1 + http 8 + stdio 3） |

## 2. 传输与协议

### 2.1 HTTP（`src/http.rs` / `src/server.rs`）

- 绑定 `127.0.0.1:<port>`（默认 47920；`--port 0` 由系统分配并在 stderr 打印 `listening on http://127.0.0.1:<port>/mcp`）。绑定失败直接报错退出，不静默换端口（与原版「端口被占用时退到任意端口」不同，见 §6）。
- 路径：只服务 `/mcp`（及 `/mcp/…`），其余 `404`。
- 方法：`POST /mcp` 处理 JSON-RPC；`DELETE /mcp` 清理会话并回 `200`（空体）；`GET` 等其余方法 `405 Method Not Allowed` + `Allow: POST, DELETE`（按任务允许的简化：不做 `GET /mcp` 的 SSE 流；回复一律纯 JSON，同原版）。
- 每个连接只处理一个请求，回复带 `Connection: close` 后关闭。连接上限 64（超出回 `503`）。
- 状态码：`200` 正常 JSON-RPC 回复；`202 Accepted` 通知（无 `id` 的消息，无响应体，含 `notifications/initialized`）；`400` HTTP 请求格式错误或请求体不是合法 JSON（后者带 JSON-RPC `-32700 Parse error`，`id: null`，同原版）；`403` Host/Origin 被拒；`404` 路径错；`405` 方法错；`408` 读超时；`413` 请求体过大；`431` 请求头过大；`501` `Transfer-Encoding`（不支持 chunked）；`505` HTTP 版本不是 1.0/1.1。
- JSON-RPC 2.0 错误码：
  - `-32700 Parse error`（HTTP 400，非法 JSON）；
  - `-32600 Invalid Request`（非对象请求体、`jsonrpc` 存在且不是 `"2.0"`、缺 `method`、`id` 类型非法）；
  - `-32601 Method not found`；
  - `-32602 Invalid params`（`tools/call` 的 `params`/`name`/`arguments` 形状错、**未知工具**）；
  - `-32000` 服务器关闭中（worker 已停止）；
  - 工具执行期错误（无效 id、越界、缺参、unsupported 等）按 MCP 规范放在 `result` 里：`{content:[{type:"text",text}], isError:true}`，同原版。
- 会话：`initialize` 生成 `Mcp-Session-Id`（大写 UUID，同原版）并记录 `clientInfo.name`；后续响应回显请求里的 `Mcp-Session-Id`。会话表上限 256，超出淘汰最旧。未知会话 id 也会被记住为 `"Agent"`（同原版行为，不做强制校验）。
- 协议版本协商：`["2025-06-18", "2025-03-26", "2024-11-05"]`（原版顺序），客户端请求其中一个则回显，否则回最新 `2025-06-18`。
- `serverInfo`: `{name:"editroom", title:"Editroom", version:"1.0"}`；`capabilities`: `{tools:{listChanged:false}}`；`instructions` 为面向代理的说明（改编自原版，并写明本构建哪些工具返回 unsupported）。
- `initialize` 等握手/列表/资源/提示请求**不需要** worker，立即回答；只有 `tools/call` 进 worker 队列。

### 2.2 安全策略（照原版 + 加严）

| 检查 | 规则 | 拒绝结果 |
| --- | --- | --- |
| `Host` | 必须是回环名：`127.0.0.1`、`localhost`（大小写不敏感）、`[::1]`，可带数字端口；`127.0.0.1.evil.example`、`localhost@evil`、`127.0.0.1:abc`、`0.0.0.0` 等一律拒绝；缺 Host 拒绝；**重复 Host 视为畸形请求** | `403`（重复 `Host` 为 `400`） |
| `Origin` | 缺省或空字符串放行；存在时必须 `http://` 或 `https://`，authority 主机必须是 `127.0.0.1` 或 `localhost`（可带数字端口，不允许 userinfo；`null`、`file://`、`chrome-extension://`、evil 域一律拒绝）。`[::1]` 的 Origin 与原版一样不放行 | `403` |
| 路径 | 仅 `/mcp`、`/mcp/…`；查询串忽略 | `404` |
| 方法 | 仅 `POST`、`DELETE` | `405` + `Allow: POST, DELETE` |
| 请求头 | ≤ 16 KiB、≤ 100 个字段、单行 ≤ 8 KiB；拒绝 obs-fold 续行；字段名必须是 HTTP token | `431` / `400` |
| 请求体 | `POST` 必须有合法 `Content-Length`（重复值不一致 `400`）；上限 `max_body_bytes`（默认 4 MiB）；`Transfer-Encoding` 一律 `501`，同时带 `Content-Length` 则 `400`（防走私） | `413` / `501` / `400` |
| 超时 | 读/写超时 30 s；连接线程有上限 | `408` / `503` |
| stdout | HTTP 模式 stdout 恒为空；所有日志走 stderr（初始化、每次 `tools/call` 结果一行、拒绝原因） | 证据：`mcp.log` 检查「http server stdout stays empty」 |

### 2.3 stdio（`src/stdio.rs`）

- 读：换行分隔 JSON-RPC（MCP stdio 规范），单行上限 4 MiB（超限丢弃整行并回 `-32600`，内存有界）；跳过空行；非法 JSON 回 `-32700`。
- 写：每条回复压缩为**单行** JSON + `\n` 并 flush，回复中不含裸换行；通知不输出；stdout 只有协议帧，日志走 stderr。
- 与 HTTP 共用 `protocol::dispatch` 与 `Engine::call_tool`；`--open` 指定初始工程（缺省 `new` 空工程），`open_project` 在运行中切换；`--save` 在每次成功修改后与退出（EOF/关闭）时原子保存。
- worker 的 panic 兜底同样覆盖 stdio（`catch_unwind`，回 `isError: true` 的 internal error，不终止进程）。

### 2.4 并发、锁与保存

- 单一 worker 线程独占 `Editor`（`Editor` 不是 `Sync`，并且后台 job/导出线程归它所有）；HTTP 连接线程只把 `(name, args)` 投递到队列并等待结果。
- 排队超时：`busy_timeout`（默认 15 s）内未被 worker 取走的调用被原子地标为 `Cancelled`，worker 跳过不执行，客户端收到 busy 工具错误；已被取走（Running）的调用一定执行完并返回（与原版「被窗口接走就执行完，未被接走就回 busy 且什么都不改」一致）。
- 所有互斥锁用 `util::lock` 在中毒时恢复 guard；工具 handler panic 被 `catch_unwind` 捕获并转成错误（`worker::tests::a_panicking_handler_becomes_an_error_and_the_worker_survives`）。
- `--save <path>`：成功且会修改文档的工具执行后，若 `Editor::is_dirty()` 则原子保存到该路径，并在结果里附 `autosaved_to`（失败附 `autosave_error`，不吞错误）；worker 关闭时再保存一次。`save` 工具缺省目标顺序：显式 `path` → `--save` → 工程自身文件 → 报错。
- 读工具 / playhead 状态 / `save` / `export` / `open_project` 不触发自动保存。`open_project` 在工程 dirty 时需 `force: true`，否则拒绝（避免静默丢弃未保存修改）。

## 3. 工具集与原版对照

`tools/list` 返回的 56 个定义（JSON Schema，`inputSchema.type = "object"`）中，每个工具都有 `name/title/description/inputSchema/annotations`（`readOnlyHint`、`destructiveHint:false`、`openWorldHint:false`，同原版写法）。别名：`add_title`→`add_text`、`duplicate_clip`→`duplicate`、`set_transition`→`add_transition`、`save_project`→`save`；另有任务命名与原版命名的两套名字并行（`undo`/`redo` 与 `history`、`delete_marker` 与 `delete_markers`、`add_marker` 与 `set_marker`、`set_in_point`/`set_out_point`/`clear_in_out` 与 `set_in_out`、`set_clip_gain` 与 `set_audio`）。

### 3.1 原版 `MCPTools.swift` 45 个工具逐项对照

状态：✅ 已实现 · ◐ 已实现（受限/部分语义，见说明） · ➖ 已注册并显式返回 `unsupported`（清单如下） · ✘ 未移植（未列入 `tools/list`，原因如下）。

| # | 原版工具 | 状态 | 本实现的工具名 / 说明 |
| ---: | --- | --- | --- |
| 1 | `get_project` | ✅ | `get_project`：标题/路径/dirty/revision/sequence/playhead/tracks/clips/markers/in_out/media_count；clips 按 (track, start, id) 排序，字段对齐原版 `projectJSON`/`clipJSON`（时间 round3、UUID 大写） |
| 2 | `list_media` | ✅ | `list_media`：id/name/kind/path/folder/duration/width/height/fps/has_audio/missing |
| 3 | `import_media` | ✅ | `import_media`：文件或文件夹（递归 ≤32 层、≤10000 个媒体文件，按 `editroom_editor::import::is_media_path` 过滤），缺失路径整体报 `No file at …`；返回 `imported`（含 `new` 标记）、`failed`、`undo_label`、`summary` |
| 4 | `download_media` | ✘ | 未移植：本构建不引入 HTTP 客户端依赖（0 新依赖约束），也不做联网下载/许可证记录；原版用 URLSession 下载到「Downloaded Music」 |
| 5 | `analyze_media` | ✘ | 未移植：依赖 analysis-parity 的 `editroom-analysis`（节拍/最佳片段/场景标签），本 crate 不依赖它（两路并行开发，main 上尚无该 crate） |
| 6 | `get_transcript` | ✘ | 未移植：依赖 analysis-parity 的 whisper 兼容转写；`search_media` 的 `said` 参数返回空并附 note |
| 7 | `look_at_media` | ✘ | 未移植：需要抽帧 + 联系表拼图（原版 `ContactSheet.swift`；跨平台需 FFmpeg 抽帧 + 图像编码），不属于本次工具清单 |
| 8 | `note_media` | ✘ | 未移植：需要媒体笔记持久化（原版 `MediaNotes` 旁挂存储） |
| 9 | `get_frame` | ✘ | 未移植：需要合成渲染输出帧（多轨/调色后的画面），当前 `Editor` 只有单轨静帧解码（`request_frame`/`frame`），不等同合成结果；由 video-render 提供合成器后接入 |
| 10 | `add_clip` | ◐ | `add_clip`：支持 `asset_id` 或 `path`（不在库中先导入，计 1 个撤销步）、`track`（V1/A1… 或 track id）、`duration`（短于素材时经 `trim_group` 裁尾，**追加 + 裁剪 = 2 个撤销步**，结果带 `undo_labels`）。**限制**：`Editor::append_to_timeline` 只能放在轨道末尾，`start` 不等于轨道末尾或 `source_start > 0` 返回 `unsupported`（缺放置 API）；视频+音频生成 linked 对。错误：素材不存在/越界/时长超过素材/轨道类型不符均明确报错 |
| 11 | `add_title` | ➖ | 别名 `add_title` → `add_text`：校验 `text` 非空与 track 合法后返回 unsupported（`Editor` 无创建 Text clip 的 API） |
| 12 | `move_clip` | ➖ | `move_clip`：校验 clip/start/track 后调用 `Editor::move_clips`（当前返回 `Unimplemented`）并映射为 `move_clip is unsupported in this build: … Editor::move_clips: the project crate has no move operation yet`；若改到另一轨也明确 unsupported |
| 13 | `trim_clip` | ✅ | `trim_clip`：`start`/`end`（时间轴秒，按帧网格 snap）或 `edge`（head/tail/start/end）+ `to`；链接组走 `Editor::trim_group` 一起裁；**同时给 start+end 时因 `Editor::trim` 一次只收一条边会记录 2 个撤销步**（第二边失败会 `Editor::undo` 回滚第一边并报错）；越界/过短/重叠由 editor core 报明确错误且不改文档 |
| 14 | `set_speed` | ➖ | `set_speed`：校验 speed 0.05..100 后返回 unsupported（无 `Editor::set_speed`） |
| 15 | `set_speed_ramp` | ✘ | 未移植：项目只在 `Clip.other["ramp"]` 保留 ramp 原值，没有编辑/变速映射 API |
| 16 | `set_captions` | ✘ | 未移植：依赖转写 + caption 模型/渲染；项目模型未建模 captions（保留在 `other`） |
| 17 | `split_clip` | ✅ | `split_clip`：按帧 snap、校验在 clip 内（半帧余量同原版），`Editor::split` 同时切 linked partner，返回 `left`/`right`（含片段 JSON 与 `right_ids`）、`undo_label`、`summary` |
| 18 | `delete_clips` | ✅ | `delete_clips`（`clip_ids` + `ripple`）/`delete_clip`/`ripple_delete`：校验 id 存在，`Editor::delete` 自动展开 linked 并跳过 locked 轨；返回实际删除的 `deleted_ids`/`count`；无片段被删（如全部锁定）明确报错 |
| 19 | `remove_range` | ✘ | 未移植：`Project` 无跨轨 `rippleRemove(from:to:tracks:)`；用逐片段 ripple delete 近似会改变语义（跨边界片段不会在端点切开），不提供以免误操作；已列给 core-parity |
| 20 | `set_grade` | ➖ | `set_grade`：校验 `clip_ids`/`clip_id` 后返回 unsupported（无调色模型/`Editor::set_grade`；`Clip.other["grade"]` 仅原样保留） |
| 21 | `list_looks` | ✘ | 未移植：依赖内置 looks 与调色渲染 |
| 22 | `set_audio` | ◐ | `set_audio`：`gain_db` 走 `Editor::set_clip_gain`（clamp -60..12，返回 `clamped`、`gain_db`、`clip`）；`fade_in`/`fade_out` 非零返回 unsupported（`Clip` 有 fade 字段但无编辑 API），为 0 时仅作校验 |
| 23 | `set_transition` | ➖ | 别名 `set_transition` → `add_transition`：校验 clip/kind/duration 后返回 unsupported（无转场 API；`other["transitionIn"]` 原样保留） |
| 24 | `add_track` | ✘ | 未移植：无 `Editor::add_track`（`Project` 轨道列表没有公开编辑入口） |
| 25 | `set_sequence` | ✘ | 未移植：无 `Editor::set_sequence`（width/height/fps/hdr 无编辑 API） |
| 26 | `playback` | ◐ | `playback`：`seek` 移动服务器 playhead（帧 snap、非负），`play`/`pause` 只维护会话状态（headless 无音视频输出），结果带 `note` 说明 |
| 27 | `history` | ✅ | `history`（action undo/redo）+ 任务命名的 `undo`/`redo`：返回被撤销/重做的 undo label、`can_undo`/`can_redo`、`summary`；无可撤销时报 `Nothing to undo.`（同原版） |
| 28 | `auto_edit` | ✘ | 未移植：依赖 magic-parity 的规则规划器（`editroom-magic`，并行开发，main 尚无该 crate） |
| 29 | `save_project` | ✅ | 别名 `save_project` → `save`：可选 `path`，否则 `--save` / 工程文件；原子保存（`Editor::save`），返回 `saved_to`/`title`/`dirty:false`/`revision`；从未保存且无目标时明确报错（同原版） |
| 30 | `export` | ◐ | `export`：`path`（必须 `.mp4`）、`overwrite`（默认 false）、`timeout_seconds`（1..600，默认 240）；调用 `Editor::start_export_with` 并等待完成（超时取消并报错）；返回 `path`/`status:"done"`/`strategy`/`elapsed_seconds`/`file_size_bytes`/`ffprobe`（format、duration、streams：kind/codec/width/height/fps/sample_rate/channels/duration）/`summary`。已存在且未 overwrite 明确拒绝（`already exists`），覆盖工程/源素材由 editor core 拒绝。**限制**：editroom-export 当前只导出项目序列的 mp4（不支持原版 `name/format/shape/height/codec/quality/loudness/range_only/reframe_*` 等选项），也不支持后台不等待（总是等待）；音频 wav/竖屏/响度由 audio-parity / video-render 扩展 |
| 31 | `export_status` | ✅ | `export_status`：本 server 发起的最近 20 条导出记录（done / failed / cancelled(timeout)） |
| 32 | `search_media` | ◐ | `search_media`：`query`/`shows` 按名称/路径文本匹配（所有词都要出现，`matched_in` 标 name/path）；`shows` 不做语义场景标签、`said` 不做转写（返回空并附 note，标明未移植原因）；无参数报错 |
| 33 | `set_marker` | ◐ | `add_marker` 与别名 `set_marker`：创建标记（按帧 snap、非负、`Editor::add_marker`；同帧已有标记报 `already sits`；空 name 自动 `Marker N`）；**限制**：`color` 只支持 yellow（其它色返回 unsupported，`Editor` 无 tint API）；`set_marker` 带 `marker_id` 修改现有标记返回 unsupported |
| 34 | `delete_markers` | ✅ | `delete_marker`（单个）与 `delete_markers`（`marker_ids` 或 `all:true`）：校验存在后调用 `Editor::delete_marker`；多个标记逐个删除=多个撤销步（`undo_steps` 明示） |
| 35 | `set_in_out` | ✅ | `set_in_out`（`in`/`out`/`clear`）以及 `set_in_point`、`set_out_point`、`clear_in_out`：帧 snap、非负；`out <= in` 报 `out has to be after in.`；同时设置 in+out 时各一步撤销（2 步），`clear_in_out` 为 1 步（同原版 clear 是一步）；返回 `range`/`in`/`out` |
| 36 | `set_effects` | ✘ | 未移植：效果（Hue/Sat、Levels、Grain、蒙版、绿幕、Voice Isolation、EQ）无模型/编辑 API |
| 37 | `set_transform` | ✘ | 未移植：transform 只在 `Clip.other["transform"]` 原样保留，无编辑/渲染 API |
| 38 | `set_title_style` | ✘ | 未移植：标题文本与样式无编辑 API |
| 39 | `freeze_frame` | ➖ | `freeze_frame`：校验 clip/at/seconds 后返回 unsupported（无 `Editor::freeze_frame`） |
| 40 | `reverse_clip` | ✘ | 未移植：无倒放编辑 API，导出计划也不支持反转片段 |
| 41 | `detach_audio` | ➖ | `detach_audio`：校验 clip 后返回 unsupported（无 unlink API） |
| 42 | `duplicate_clip` | ➖ | 别名 `duplicate_clip` 与任务名 `duplicate`：校验 clip/start 后返回 unsupported（无 `Editor::duplicate_clip`） |
| 43 | `set_track` | ◐ | `set_track`：`hidden`（仅视频轨）、`muted`、`solo`（仅音频轨）、`locked` 经 `Editor::set_track_switch`；每个真正变化的开关各 1 个撤销步（固定顺序 hidden→muted→solo→locked，中途失败则撤销已应用步骤）；`label`/`gain_db` 返回 unsupported（无对应 API）。另有 `set_track_mute` / `set_track_solo` 专门工具 |
| 44 | `add_solid` | ✘ | 未移植：`ClipKind::Solid` 模型存在但无创建 solid 的 Editor API |
| 45 | `set_solid_color` | ✘ | 未移植：同 44，且无颜色编辑 API |

### 3.2 任务要求的额外工具（原版没有的命名）

| 工具 | 状态 | 说明 |
| --- | --- | --- |
| `get_timeline` | ✅ | sequence/时长/playhead/tracks/clips/markers/in_out |
| `list_clips` | ✅ | 全部片段，可选 `track` 过滤 |
| `get_clip` | ✅ | 按 `clip_id`（或 `id`）或 0 基 `index`（文档片段顺序）；越界/非法 UUID 明确报错 |
| `get_markers` | ✅ | 标记列表（id/time/name/color） |
| `get_playhead` / `set_playhead` | ✅ | 服务器 playhead 状态（session 级，不入工程）；`set` 按帧 snap、非负，返回 `changed`/`duration` |
| `list_commands` | ✅ | `editroom_editor::commands::commands()` 全表：id/title/menu/shortcuts/`enabled`（用当前 playhead 求值） |
| `find_clip` | ✅ | 按名称子串（大小写不敏感）和/或覆盖时间查找，可选 `track`/`kind` 过滤 |
| `find_empty_space` | ✅ | 指定轨道上 ≥`duration` 的第一个空隙（`after`/`before` 约束），无则 `found:false` |
| `clip_at_time` | ✅ | 给定时间覆盖的片段（单轨或全轨） |
| `move_clips` | ➖ | 校验 `moves[]` 后按统一规则返回 unsupported（`Editor::move_clips` 未实现；不同目标时间/换轨会被明确拒绝说明原因） |
| `split_at_playhead` | ✅ | 按 `time`（缺省 playhead）或 `clip_ids` 选择，`Editor::split_at`；无片段被切时 `changed:false` 且附 note |
| `open_project` | ✅ | 打开 `.room`/`.cutplay` 或 `"new"` 空工程，重置 playhead/导出记录；当前 dirty 时需 `force:true`，否则拒绝 |
| `delete_clip` / `ripple_delete` | ✅ | 分别包装 `Editor::delete(ids, false/true)` |
| `duplicate` / `detach_audio` / `freeze_frame` / `add_text` | ➖ | 显式 unsupported（同 §3.1） |
| `get_grade` / `set_grade` | ➖ | 显式 unsupported（同 §3.1） |
| `add_transition` / `set_transition` / `set_speed` | ➖ | 显式 unsupported（同 §3.1） |
| `set_clip_gain` | ✅ | 单片段增益（clamp -60..12，返回 `clamped`、`gain_db`、`clip`） |
| `set_track_mute` / `set_track_solo` | ✅ | 布尔值必填，经 `Editor::set_track_switch`；轨道可用 `V1`/`A1` 名称或 track id |
| `add_marker` / `delete_marker` | ✅ | 见 §3.1 #33/#34 |
| `set_in_point` / `set_out_point` / `clear_in_out` | ✅ | 见 §3.1 #35 |
| `undo` / `redo` | ✅ | 见 §3.1 #27 |
| `save` | ✅ | 见 §3.1 #29 |

### 3.3 结果格式与错误模型

- 成功：`result = {content:[{type:"text", text: pretty_json(payload)}], isError:false}`（与 MCP 规范一致；与原版一样用文本载体放 JSON）。
- 工具错误：`result = {content:[{type:"text", text: message}], isError:true}`；消息明确区分：
  - 无效/未知 UUID：`invalid clip id: … is not a UUID` / `No clip with id …; get_project lists them.`
  - 越界：`clip index N is out of range (the project has M clips)`、`X s isn't inside the clip (a–b)`、`duration … is longer than …`；
  - 缺参：`missing required argument \`clip_id\``、`give start and/or end (or edge and to)`、`Give name and/or time.` 等；
  - 未知工具：JSON-RPC `-32602` `Unknown tool: <name>`；
  - 未实现能力：`<tool> is unsupported in this build: <缺什么>; listed for core-parity.`
- 每个修改文档的工具返回：`changed`、`undo_label`（最后一步）、`undo_labels`（本次调用所有撤销步标签）、`undo_steps`、`summary`（duration/clip_count/track_count/marker_count/dirty/revision/playhead）；成功自动保存时附 `autosaved_to`。
- 时间输出统一 `round3`（3 位小数），内部按 30 fps 等项目帧率 `snap_frame`；UUID 输出大写带连字符（原版 `uuidString` 风格）。

## 4. 证据

### 4.1 外部 MCP 客户端冒烟（`scripts/mcp-smoke.sh` + `scripts/mcp-smoke.py`）

- 客户端：Python 3 标准库（`http.client` 真实 socket；`subprocess` 管道驱动 stdio），**不是**本 crate 的 Rust 客户端。
- 流程：
  1. `scripts/mcp-smoke.sh` 构建 `editroom-mcp`（`-j 2`），按需用 `scripts/gen-test-media.sh` 生成 `.media/clip-a.mp4`、`.media/music.m4a`，调用 `scripts/mcp-smoke.py`。
  2. `editroom-mcp --http new --port 0 --save <work>/autosave.room`（只绑 127.0.0.1；从 stderr 的 `listening on http://127.0.0.1:<port>/mcp` 解析端口）。
  3. HTTP 安全策略（原始 Host/Origin 请求）：evil Host→403、evil Origin→403、`Origin: null`→403、回环 Origin→200、GET /mcp→405+Allow、非 /mcp→404、坏 JSON→400+-32700。
  4. `initialize`→`notifications/initialized`(202 无体)→`tools/list`（≥45 且覆盖全部必需工具名、每个 schema 为 object 且有 annotations）→`ping`。
  5. 工具序列：`get_project`（空工程）→`import_media`（clip-a + music）→`list_media`→`search_media`（name 命中 / said 无转写 note）→`add_clip`（V1+duration 3.0，生成 linked 音画对，2 撤销步）→`get_clip`/`list_clips`→`split_clip`(1.5)→`trim_clip`(end/edge)→`add_marker`/`get_markers`→`set_in_point`/`set_out_point`/`clear_in_out`/`set_in_out`→`set_clip_gain`→`set_track_mute`/`set_track_solo`→`set_playhead`/`get_playhead`→`find_clip`/`clip_at_time`/`find_empty_space`→`add_marker`→`undo`→`redo`→`delete_marker`→`save`（检查 `.room` 内容：version 1、4 片段、1 标记）→`export`（真实 ffmpeg 导出 mp4，检查 h264+aac、时长≈2.5s、文件大小与 ffprobe）→ 再次 export 同路径无 overwrite 被拒→`export_status`→ 未支持工具（set_grade/get_grade/move_clip/move_clips/duplicate/detach_audio/freeze_frame/add_text/set_speed/add_transition）均 `isError` 且含 `unsupported`→错误路径（坏 UUID、未知 id、index 越界、缺边、split 越界、add_clip 非末尾 start、import 缺失路径、未知工具 -32602）→`open_project` 重新打开保存的工程（4 clips/1 marker）。
  6. 终止 HTTP 服务并断言 **stdout 为空**（只有 stderr 有日志）。
  7. stdio 管道：`editroom-mcp --stdio --open new --save <work>/stdio.room`，逐行交互 `initialize`→`notifications/initialized`→`tools/list`→`import_media`→`add_clip`(1.0s)→`split_clip`(0.5)→`add_marker`→`save`→`export`→`get_project`；关闭 stdin 后退出码 0、每行都是单行合法 JSON、stdout 无杂讯、stderr 有启动日志；自动保存与显式保存文件存在、导出文件存在。
- 结果：**129 项断言全部 PASS**，完整日志 `docs/evidence/p2/mcp/mcp.log`（210 行，含 server/stdio stderr 脱敏抄录；端口、临时目录、会话 UUID 均在写日志前替换为 `<port>`/`<work>`/`<uuid>`，连续两次运行 `diff` 逐字节一致）。
- 重跑：`CARGO_JOBS=2 scripts/mcp-smoke.sh`（退出码 0 才是成功）。

### 4.2 Rust 测试（`cargo test -p editroom-mcp -j 2`，41 个）

- lib 单测 29：
  - `protocol::tests`（10）：版本协商与未知版本回退、通知 202 无体、ping/空列表、tools/list、tools/call 包装/未知工具 -32602/坏 params、未知方法 -32601、坏请求 -32600、busy/stopped 渲染、会话回显与删除、会话表 256 上限淘汰；
  - `http::tests`（4）：Host 允许/拒绝矩阵、Origin 允许/拒绝矩阵、请求头解析（版本 505、畸形 400、obs-fold 400、非法字段名 400）、终止符/token；
  - `worker::tests`（4）：串行调用与结果、busy 超时取消且未执行、panic 转错误且 worker 存活、关闭后调用 Stopped；
  - `tools::tests`（3）：56 个定义 schema/annotations 完备、名字唯一且覆盖任务必需集合、required 字段都在 `properties` 中；
  - `engine::tests`（6）：手写 WAV（不依赖外部 ffmpeg）跑 import→add_clip（含限制 duration 2 步）→trim（head/tail/edge→to/错误回滚）→split_clip/split_at_playhead→undo/redo/history→marker→in/out→gain/set_audio→track 开关/track id→定位工具→未支持工具→save/open_project→全部校验错误；按 `path` 的 add_clip（先导入，undo_labels=[Import, Add to Timeline, Trim]）；dirty 工程 open_project 需 force；空时间线 export 失败不 panic 且不留文件；shutdown 自动保存；解析器/`payload_duration`/`is_mutating` 形状检查；
  - `cli::tests`（2）：项目参数解析、用法错误退出码 2。
- 集成测试：
  - `tests/http.rs`（8）：真实 socket 握手+tools/list+get_project、Host/Origin 拒绝矩阵（含重复 Host 400）、路径/方法/分帧（405+Allow、404、DELETE、chunked 501、TE+CL 400、坏 Content-Length 400、505、畸形请求 400）、431/413 限制、JSON-RPC 错误与工具错误路径、8 并发请求串行无错、head 阶段 403 不等请求体、短 busy_timeout 配置生效；
  - `tests/stdio.rs`（3）：真实二进制 stdio 交互（握手、tools/list、get_project、add_marker+自动保存文件内容、get_markers、history undo、未知工具 -32602、坏行 -32700、EOF 退出 0、stderr 日志）、用法错误/`--help` stdout 为空、缺失工程干净失败；
  - `tests/flow.rs`（1）：真实 ffmpeg 生成 320×180 2s 带声片段，完整序列 import→add_clip(duration)→split→trim（含链接组断言）→marker→in/out→gain→track 开关→playhead→定位工具→undo/redo/history→delete_marker(s)/set_marker→save（检查 `.room` JSON：4 clips/1 marker）→export（ffprobe h264+aac、1920×1080、≈0.8s）→冲突拒绝→overwrite 成功→export_status→全部 unsupported/校验错误→open_project 重开；无 ffmpeg 时打印 `SKIPPED` 跳过（本机已实际运行通过）。

### 4.3 红 → 绿记录（开发中实际出现过的失败与修复）

| 失败（红） | 根因 | 修复（绿） |
| --- | --- | --- |
| `engine_tests::wav_flow…` 期望 trim head to 0.05 得 0.05，实际 0.067 | `snap_time` 按 30 fps 帧网格 snap（0.05→0.0667），是预期行为 | 测试改用帧对齐时间（0.1/0.2/0.3、split 0.2、playhead 5/30），并断言 snap 后的值 |
| 同测试 `set_track` 断言 1 步实际 2 步 | 同一调用同时改了 muted 与 locked 两个开关 | 断言 `undo_labels == ["Unmute Track","Lock Track"]`（每次变化 1 步、顺序固定） |
| 同测试 solo 报错断言大小写不符 | editor core 返回 `Solo applies to audio tracks only…` | 断言改为大小写不敏感匹配 `audio tracks only` |
| `tests/flow` 期望 playhead 0.25 得 0.267 | 0.25s 在 30fps 不在帧网格（7.5 帧→8 帧） | 改用帧对齐 0.5s |
| `tests/flow` 期望导出视频 320×180 得 1920×1080 | 导出按工程序列尺寸（`Editor::empty` 为 1920×1080）渲染，源片段被缩放 | 断言导出为工程序列尺寸 1920×1080（ffprobe 实测 h264+aac、时长≈0.8s） |
| `tests/http` 重复 Host 期望 403 实际 400 | 最初把重复 Host 与非法 Host 混在一起回 403 | 重复 Host 视为畸形请求回 400（单 Host 非回环仍 403），测试保持 400 |
| `tests/http` TE+CL 期望 400 实际 501 | 先判 chunked 再判双分帧 | 先判同时存在 `Transfer-Encoding` 与 `Content-Length` →400，再判非 identity 编码 →501 |
| `scripts/mcp-smoke.py` 3 项失败：edge/to trim 1.25、playhead 0.75 | 同上帧 snap（1.25→1.267、0.75→0.767） | 启用例改为帧对齐 1.2 / 0.5；日志 scrubbing 增加端口/UUID/头部行处理，重跑两次 `diff` 一致 |

## 5. 给 core-parity 的缺失能力清单（`Editor` / `Project` 公开 API）

按影响从大到小（本次通过现有公开 API 无法实现，MCP 侧已显式 unsupported 或标注限制）：

1. **放置/移动**：`Editor::append_to_timeline` 只能追加到轨道末尾，无 `place(asset, track, start, source_start, duration)` 与 `Editor::move_clips`（当前 `UNIMPLEMENTED`）及跨轨移动 → `add_clip` 的 `start`/`source_start` 无法支持、`move_clip`/`move_clips` unsupported；`add_clip(duration)` 只能 append+trim 两个撤销步。
2. **原子多步编辑**：`Editor::trim` 一次一条边（同时裁首尾需 2 步，原版一次 mutate）；`set_in_point`/`set_out_point` 分开 2 步（原版 `set_in_out` 一次）；`set_track_switch` 一次一个开关；`delete_marker` 一次一个标记；`add_clip(duration)` 追加+裁剪 2 步。需要批量/组合的一步撤销入口。
3. **片段操作**：`Editor::duplicate_clip`、`detach_audio`（unlink `link_id`）、`freeze_frame`、`add_text`（创建 `ClipKind::Text`）、`set_speed`/speed ramp、`reverse_clip`、`remove_range(from,to,tracks)`（跨轨 ripple 删除并在端点切开）。
4. **调色/转场/效果**：clip grade 模型 + `get/set_grade`（当前 `grade` 只在 `Clip.other` 原样保留）；`transition_in` 的 `add_transition`/`set_transition`；`set_effects`/`set_transform`/`set_title_style`/`add_solid`/`set_solid_color`。
5. **音频**：`set_audio` 的 `fade_in`/`fade_out`（`Clip` 有字段，无编辑 API）；轨道 `label` 与 `gain_db` 编辑（`set_track`）。
6. **标记**：marker tint 设置（`add_marker` 目前恒为 yellow）、修改现有标记时间/名称/tint（`set_marker` with `marker_id`）。
7. **工程级**：`add_track`、`set_sequence`（width/height/fps/hdr）。
8. **供后续工作流接入**：`editroom-analysis`（转写/语义搜索/节拍/联系表 → `get_transcript`/`analyze_media`/`look_at_media`/`note_media` 与 `search_media` 的 shows/said）、`editroom-render` 合成器（`get_frame`）、`editroom-magic`（`auto_edit`）、下载 http 客户端（`download_media`）、导出选项扩展（format/shape/loudness/range_only/reframe → `export`）。

## 6. 未验证 / 已知限制

- **未在 Linux/Windows 实机验证**：仅 macOS arm64 上构建/测试/冒烟；代码只用标准库网络/线程/文件（无平台特定调用），但跨平台行为未实测。
- **不连接 GUI 进程**：原版 `Editroom --mcp` 是把请求代理给正在运行的应用窗口、操作同一份界面工程；本构建的 HTTP/stdio 都是**独立 headless 进程**，持有自己的 `Editor`（`--http <project>` / `--open` 打开，`open_project` 切换），与 GUI 应用进程互不同步。管线状态接入 GUI（设置/状态显示）属于 ui-parity Wave 2。
- **Streamable HTTP 简化**：不提供 `GET /mcp` 的 SSE 服务端推送流（按任务允许简化，返回 405）；所有回复是单次纯 JSON（与原版相同）；不解析 `Mcp-Session-Id` 强制校验；不处理 `Accept: text/event-stream` 降级协商（始终回 `application/json`）；不支持 `Transfer-Encoding: chunked`（501）。
- **多撤销步的工具**：`add_clip`（带 duration）、`trim_clip`（同时 `start`+`end`）、`set_in_out`（同时给 in 与 out）、`delete_markers`（多个）、`set_track`（多个开关）会记录多个 editor 撤销步；结果显式给出 `undo_labels`/`undo_steps`，但「一次调用一步撤销」未满足，受 §5 第 2 条限制。
- **`add_clip` 限制**：只能放到轨道末尾（`start` 必须等于该轨道当前末尾，否则 unsupported）；`source_start` 必须为 0；不能指定换轨音频轨（视频带声时音频固定落在 A1 的同一时间）。
- **`export` 限制**：只走 `Editor::start_export_with` 的 mp4 计划（项目序列尺寸/帧率、H.264+AAC），不支持原版的 format/shape/height/codec/quality/loudness/range_only/reframe 等参数，也不支持非阻塞后台导出（始终等待，`export_status` 只列已完成/失败/超时记录）；超时 `job.cancel()` 后立即返回，editor 侧导出线程异步收尾（下一次导出可能短暂报 busy）。
- **`playback`**：headless 无音视频输出，`play`/`pause` 只维护 `playing` 布尔状态，`seek` 只移动服务器 playhead；不驱动真实播放或音频设备。
- **`search_media`**：没有语义标签与转写，只按名称/路径文本匹配；`said` 仅返回 note。
- **`get_frame`/`look_at_media`/`analyze_media`/`get_transcript`/`note_media`/`download_media`/`auto_edit`** 未移植（见 §3.1 与 §5）。
- **端口占用**：与原版不同，`--http` 绑定端口失败直接退出（stderr 报错）而不静默换随机端口；脚本可用 `--port 0` 并解析 stderr 的 `listening on …`。
- **busy 路径**：通过 worker 单测（人为慢 handler）与 protocol 单测覆盖；未用真实慢工具（例如 >15s 导出）在 HTTP 上做端到端 busy 断言。
- **`open_project force: true`** 会丢弃未保存修改（这是显式参数）；`--save` 的自动保存只发生在成功且会改动文档的工具之后及 shutdown，不覆盖 `open_project` 的强制切换。
- **Windows 路径**：`~/` 展开依赖 `$HOME`；未在 Windows 环境验证。
- **CLI `--http` 常驻**：进程靠 SIGINT/SIGTERM 结束（无自定义信号处理）；`--save` 在每次修改后已落盘以保证被杀也不丢改动。

## 7. 门禁与命令结果

环境：macOS arm64（Darwin 27.2.0），`rustc 1.100.0 (0ef1bc386 2026-11-09)`，`cargo 1.100.0`；所有 cargo 命令 `-j 2`；
按 AGENTS.md §11「要共享就显式 export」，本次门禁显式共享外盘 target 目录
`CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94`（目录只在外盘；该门禁运行于代码提交
`f94934f`，当时工作区仅多出本证据提交将纳入的 `docs/evidence/p2/` 与 `scripts/mcp-smoke.*` 3 个未跟踪路径）。

| 命令 | 退出码 | 结果 / 证据 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | 无格式漂移 |
| `cargo clippy --workspace --all-targets -j 2 -- -D warnings` | 0 | 全 workspace 无 warning（含 `editroom-mcp` lib/tests） |
| `cargo test --workspace -j 2` | 0 | 36 个测试二进制，387 passed / 0 failed（其中 `editroom-mcp` 41 个） |
| `scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame`（2940×1846 px，202542 colours） |
| `scripts/api-snapshot.sh --check` | 0 | `public API snapshot is up to date`（已含 `## editroom-mcp` 小节） |
| `python3 scripts/dup-ledger.py --check` | 0 | `no unlisted duplicates, 1 ledger row(s) valid` |
| `CARGO_JOBS=2 scripts/mcp-smoke.sh` | 0 | `MCP SMOKE OK: 129 checks passed`，日志 `docs/evidence/p2/mcp/mcp.log`（HEAD `f94934f`） |
| `LOG_DIR=docs/evidence/p2/mcp/gates scripts/gates.sh` | 0 | 10 项子门禁全 0：`build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0`，`GATES GREEN`；汇总 `docs/evidence/p2/mcp/gates/summary.txt` |

备注：
- `cargo` 命令若走交互 shell 的 `cargo` 包装函数会把 `CARGO_TARGET_DIR` 改回 worktree 专属外盘目录；本次直接门禁/脚本用显式共享目录复用已编译依赖（`command cargo` / 导出环境变量给脚本），两者都在外盘。
- 单个 crate 的验证命令 `cargo test -p editroom-mcp -j 2` 同样退出码 0（29 lib 单测 + flow 1 + http 8 + stdio 3）。
- 证据提交（`docs/evidence/p2/mcp/**` + `scripts/mcp-smoke.*`）位于代码提交 `f94934f` 之上，不改变被测代码；门禁日志中的 `HEAD f94934f` 即被测代码提交。
