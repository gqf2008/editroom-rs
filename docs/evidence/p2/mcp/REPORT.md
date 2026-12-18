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
| 工具 | `tools/list` 共 **62** 个定义（见 §9 更新；原 56 + 6 新定义），原 13 个 unsupported 定义均已接通，**无整工具恒 unsupported**；未列入的原版工具 13 个见 §9.1；所有工具参数按 JSON Schema 校验未知键 |
| 并发 | 单一 worker 线程独占 `Editor`，工具调用串行；排队超过 `busy_timeout`（默认 15 s，同原版 toolWait）的调用被取消且不执行，回复 `isError: true` 的 busy 文本（同原版语义：什么都没改） |
| 证据日志 | `docs/evidence/p2/mcp/mcp.log`（集成/评审后 **210** 项外部客户端断言，重跑逐字节一致；见 §9.2/§9.3）；门禁日志 `docs/evidence/p2/mcp/gates/` |
| 单元/集成测试 | 54 个测试（40 lib 单测 + flow 1 + http 9 + stdio 4；§9 新增回归） |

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
| `Origin` | 缺省或空字符串放行；存在时必须 `http://` 或 `https://`，authority 主机必须是 `127.0.0.1` 或 `localhost`（可带数字端口，不允许 userinfo；`null`、`file://`、`chrome-extension://`、evil 域一律拒绝）。`[::1]` 的 Origin 与原版一样不放行。**重复 `Origin` 视为畸形请求** | `403`（重复 `Origin` 为 `400`） |
| 路径 | 仅 `/mcp`、`/mcp/…`；查询串忽略 | `404` |
| 方法 | 仅 `POST`、`DELETE` | `405` + `Allow: POST, DELETE` |
| 请求头 | ≤ 16 KiB、≤ 100 个字段、单行 ≤ 8 KiB；拒绝 obs-fold 续行；字段名必须是 HTTP token | `431` / `400` |
| 请求体 | `POST` 的 `Content-Length` 只接受纯数字（前导 `+`/`-`/空白外的非数字一律拒绝），**重复的 `Content-Length`（相同或不同值）一律拒绝**；上限 `max_body_bytes`（默认 4 MiB）；`Transfer-Encoding` 一律 `501`，同时带 `Content-Length` 则 `400`（防走私） | `413` / `501` / `400` |
| 超时 | **每个请求头 + 体共享一个总时限** `request_timeout`（默认 30 s，写入/读取每次等待都取剩余预算，慢速滴流无法延长请求）；写超时 30 s；连接线程有上限 | `408` / `503` |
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
- `--save <path>`：启动时必须是 `.room`/`.cutplay` 工程文件（否则启动报错）；成功且会修改文档的工具执行后，若 `Editor::is_dirty()` 则先过保存守卫（见下）再原子保存，并在结果里附 `autosaved_to`（失败/被拒附 `autosave_error`，不吞错误）；worker 关闭时同样先过守卫再保存。`save` 工具缺省目标顺序：显式 `path` → `--save` → 工程自身文件 → 报错。**`open_project` 成功切换工程后清空 `--save` 目标**（结果里 `auto_save_cleared` 标明），旧自动保存路径不会再写入新工程。
- **保存/导出路径守卫**（P1 修复）：显式 `save` 的 `path` 与 `--save` 目标必须是工程文件（`editroom_editor::is_project_file`：`.room`/`.cutplay`，大小写不敏感）；拒绝目录；拒绝等于任一媒体素材的 `path`/`playablePath`；拒绝等于活动/已结束导出作业的输出目标（`Editor::active_export().output()`）；显式 `path` 若指向**其它**已存在文件（含别的 `.room` 工程）一律拒绝——只有工程自身文件或 `--save` 目标可被覆盖。`export` 在调用 `Editor::start_export_with` 之前同样用规范化比较检查目标不等于工程文件、媒体素材与 `--save` 文件。所有比较走 `util::paths_equal`：存在的文件按 Unix **dev+ino**（捕获符号链接与 APFS/Windows 大小写变体/硬链接），缺失目标按**规范化父目录 + 文件名**（macOS/Windows 下文件名大小写折叠）。editor core `export_job.rs` 的导出守卫本身仍是词法比较，mcp 侧先做的规范化检查补上了符号链接/大小写缺口（见 §5）。
- 读工具 / playhead 状态 / `save` / `export` / `open_project` 不触发自动保存。`open_project` 在工程 dirty 时需 `force: true`，否则拒绝（避免静默丢弃未保存修改）。
- worker 关闭（`Worker::shutdown`）先置共享取消标志（`Engine::shutdown` 的导出等待循环据此取消在途导出并读取最终结果）、再排入 Shutdown 命令，等 shutdown hook 最多 10 s，并在独立 join 线程上最多等 5 s；超时只记 stderr、不再阻塞进程。`McpServer::shutdown` 只停 accept 线程并调 `Worker::shutdown`，不再有无效的 active 等待句。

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
| 10 | `add_clip` | ◐ | `add_clip`：支持 `asset_id` 或 `path`（相对/`~` 解析为绝对路径；不在库中时先用 `probe_asset` 探测，**所有参数校验通过后才导入**，计入 `Import` 撤销步，路径一律以绝对路径返回在 `imported_asset.path`）、`track`（V1/A1… 或 track id）、`duration`（短于素材时经 `trim_group` 裁尾，**追加 + 裁剪 = 2 个撤销步**，结果带 `undo_labels`）。校验包含轨道存在/类型匹配/**轨道是否锁定**；后续步骤失败时按本次已记录的步数 `Editor::undo` 回滚内容（历史留 redo 栈、dirty 保持，见 §6）。**限制**：`Editor::append_to_timeline` 只能放在轨道末尾，`start` 不等于轨道末尾或 `source_start > 0` 返回 `unsupported`（缺放置 API）；视频+音频生成 linked 对。错误：素材不存在/越界/时长超过素材/轨道类型不符/锁定轨均明确报错且不改文档 |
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
| 26 | `playback` | ◐ | `playback`：`seek` 移动服务器 playhead（帧 snap；**负数钳到 0**，与原版 `max(0, time)` 一致，结果带 `clamped`），`play`/`pause` 只维护会话状态（headless 无音视频输出），结果带 `note` 说明 |
| 27 | `history` | ✅ | `history`（action undo/redo）+ 任务命名的 `undo`/`redo`：返回被撤销/重做的 undo label、`can_undo`/`can_redo`、`summary`；无可撤销时报 `Nothing to undo.`（同原版） |
| 28 | `auto_edit` | ✘ | 未移植：依赖 magic-parity 的规则规划器（`editroom-magic`，并行开发，main 尚无该 crate） |
| 29 | `save_project` | ✅ | 别名 `save_project` → `save`：可选 `path`（必须 `.room`/`.cutplay`），否则 `--save` / 工程文件；**保存守卫**拒绝素材、活动导出目标、非工程扩展名、目录与其它已存在文件（规范化比较含符号链接/大小写变体；只有工程自身文件或 `--save` 目标可覆盖），`--save` 目标同样受守卫；原子保存（`Editor::save`），返回 `saved_to`/`title`/`dirty:false`/`revision`；拒绝时文件不被触碰；从未保存且无目标时明确报错（同原版） |
| 30 | `export` | ◐ | `export`：`path`（必须 `.mp4`，相对/`~` 解析为绝对路径）、`overwrite`（默认 false）、`timeout_seconds`（1..600，默认 240）；调用 `Editor::start_export_with` 并等待完成。**超时/关闭竞态**：超时或 shutdown 置取消后，在 5 s 宽限内读 `ExportJob::result()` 的最终结果来决定状态与返回（`done`（附 note `completed before cancellation took effect`）/`cancelled: timeout` / `cancelled: shutdown` / `failed: …` / 仍未停时诚实记 `cancelling: …` 并报错）；返回 `path`/`status:"done"`/`strategy`/`elapsed_seconds`/`file_size_bytes`/`ffprobe`（format、duration、streams：kind/codec/width/height/fps/sample_rate/channels/duration）/`summary`。已存在且未 overwrite 明确拒绝（`already exists`）；导出目标先经规范化守卫拒绝工程文件/素材/`--save` 文件（含符号链接/大小写变体）。**限制**：editroom-export 当前只导出项目序列的 mp4（不支持原版 `name/format/shape/height/codec/quality/loudness/range_only/reframe_*` 等选项），也不支持后台不等待（总是等待）；音频 wav/竖屏/响度由 audio-parity / video-render 扩展 |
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
| `get_playhead` / `set_playhead` | ✅ | 服务器 playhead 状态（session 级，不入工程）；`set` 按帧 snap、**负数钳到 0**（同原版 seek，结果含 `requested`/`clamped`），返回 `changed`/`duration` |
| `list_commands` | ✅ | `editroom_editor::commands::commands()` 全表：id/title/menu/shortcuts/`enabled`（用当前 playhead 求值） |
| `find_clip` | ✅ | 按名称子串（大小写不敏感）和/或覆盖时间查找，可选 `track`/`kind` 过滤 |
| `find_empty_space` | ✅ | 指定轨道上 ≥`duration` 的第一个空隙（`after`/`before` 约束），无则 `found:false` |
| `clip_at_time` | ✅ | 给定时间覆盖的片段（单轨或全轨） |
| `move_clips` | ➖ | 校验 `moves[]` 后按统一规则返回 unsupported（`Editor::move_clips` 未实现；不同目标时间/换轨会被明确拒绝说明原因） |
| `split_at_playhead` | ✅ | 按 `time`（缺省 playhead）或 `clip_ids` 选择，`Editor::split_at`；无片段被切时 `changed:false` 且附 note |
| `open_project` | ✅ | 打开 `.room`/`.cutplay` 或 `"new"` 空工程（路径解析为绝对路径并在 `opened` 返回），重置 playhead/导出记录并**清空 `--save` 自动保存目标**（`auto_save_cleared`）；当前 dirty 时需 `force:true`，否则拒绝 |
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
- 路径语义：`import_media`、`add_clip(path)`、`open_project`（即连接/打开工程的入口，对应原版客户端的 connect/工程操作）、`save`、`export` 接受相对路径或 `~/…`，统一切换为**绝对路径**存储/返回（`imported[].path`、`imported_asset.path`、`opened`、`saved_to`、`export.path`）；素材列表与导出记录里的路径因此都是绝对路径（证据日志做脱敏）。
- 片段排序按**数值轨道序**：音频 A1…An 在前、视频 V1…Vn 在后，同类内按轨道索引数字大小（V2 在 V10 前），再按 start、id（`compare_clips`；`get_project`/`list_clips`/`find_clip`/`clip_at_time` 共用）。

## 4. 证据

### 4.1 外部 MCP 客户端冒烟（`scripts/mcp-smoke.sh` + `scripts/mcp-smoke.py`）

- 客户端：Python 3 标准库（`http.client` 真实 socket；`subprocess` 管道驱动 stdio），**不是**本 crate 的 Rust 客户端。
- 流程：
  0. 脚本先检查 ffmpeg 可用（`FFMPEG_BIN`/Homebrew/PATH；缺失直接失败并提示），保证导出步骤与 `tests/flow.rs` 的 SKIPPED 情况在门禁里可见——`flow.rs` 无 ffmpeg 时打印 `SKIPPED` 跳过，而 `mcp-smoke` 与 `smoke.sh` 需要 ffmpeg 环境，不会静默绿。
  1. `scripts/mcp-smoke.sh` 构建 `editroom-mcp`（`-j 2`），按需用 `scripts/gen-test-media.sh` 生成 `.media/clip-a.mp4`、`.media/music.m4a`，调用 `scripts/mcp-smoke.py`。日志默认写入系统临时目录的 `editroom-mcp-smoke-*.log`（结束时打印路径）；`MCP_SMOKE_LOG=<path>` 指定证据路径；`HEAD` 行由脚本在运行时刻用 `git rev-parse --short HEAD` 注入（`MCP_SMOKE_HEAD` 可覆盖），日志本身不含时间戳/端口/机器路径。
  2. `editroom-mcp --http new --port 0 --save <work>/autosave.room`（只绑 127.0.0.1；从 stderr 的 `listening on http://127.0.0.1:<port>/mcp` 解析端口）。
  3. HTTP 安全策略（原始 Host/Origin 请求）：evil Host→403、evil Origin→403、`Origin: null`→403、回环 Origin→200、GET /mcp→405+Allow、非 /mcp→404、坏 JSON→400+-32700。
  4. `initialize`→`notifications/initialized`(202 无体)→`tools/list`（≥45 且覆盖全部必需工具名、每个 schema 为 object 且有 annotations）→`ping`。
  5. 工具序列：`get_project`（空工程）→`import_media`（clip-a + music）→`list_media`→`search_media`（name 命中 / said 无转写 note）→`add_clip`（V1+duration 3.0，生成 linked 音画对，2 撤销步）→`get_clip`/`list_clips`→`split_clip`(1.5)→`trim_clip`(end/edge)→`add_marker`/`get_markers`→`set_in_point`/`set_out_point`/`clear_in_out`/`set_in_out`→`set_clip_gain`→`set_track_mute`/`set_track_solo`→`set_playhead(-1)`/`playback seek(-2)` 负数钳 0→`set_playhead`/`get_playhead`→`find_clip`/`clip_at_time`/`find_empty_space`→`add_marker`→`undo`→`redo`→`delete_marker`→`save`（检查 `.room` 内容：version 1、4 片段、1 标记；再测保存守卫：非工程扩展名被拒、其它已存在 `.room` 被拒、保存到工程自身文件允许）→`export`（真实 ffmpeg 导出 mp4，检查 h264+aac、时长≈2.5s、文件大小与 ffprobe）→ 再次 export 同路径无 overwrite 被拒→`export_status`→ 未支持工具（set_grade/get_grade/move_clip/move_clips/duplicate/detach_audio/freeze_frame/add_text/set_speed/add_transition）均 `isError` 且含 `unsupported`→错误路径（坏 UUID、未知 id、index 越界、缺边、split 越界、add_clip 非末尾 start、import 缺失路径、未知工具 -32602）→`open_project` 重新打开保存的工程（4 clips/1 marker）。
  6. 终止 HTTP 服务并断言 **stdout 为空**（只有 stderr 有日志）。
  7. stdio 管道：`editroom-mcp --stdio --open new --save <work>/stdio.room`，逐行交互 `initialize`→`notifications/initialized`→`tools/list`→`import_media`→`add_clip`(1.0s)→`split_clip`(0.5)→`add_marker`→`save`→`export`→`get_project`；关闭 stdin 后退出码 0、每行都是单行合法 JSON、stdout 无杂讯、stderr 有启动日志；自动保存与显式保存文件存在、导出文件存在。
- 结果：**137 项断言全部 PASS**，完整日志 `docs/evidence/p2/mcp/mcp.log`（含 server/stdio stderr 脱敏抄录；端口、临时目录、会话 UUID 均在写日志前替换为 `<port>`/`<work>`/`<uuid>`，连续两次运行 `diff` 逐字节一致；`HEAD` 行是运行时的代码提交，由调用脚本注入）。
- 重跑：`MCP_SMOKE_LOG=docs/evidence/p2/mcp/mcp.log CARGO_JOBS=2 scripts/mcp-smoke.sh`（退出码 0 才是成功；不设 `MCP_SMOKE_LOG` 时日志落系统临时目录并打印路径）。

### 4.2 Rust 测试（`cargo test -p editroom-mcp -j 2`，53 个）

- lib 单测 39：
  - `protocol::tests`（10）：版本协商与未知版本回退、通知 202 无体、ping/空列表、tools/list、tools/call 包装/未知工具 -32602/坏 params、未知方法 -32601、坏请求 -32600、busy/stopped 渲染、会话回显与删除、会话表 256 上限淘汰；
  - `http::tests`（4）：Host 允许/拒绝矩阵、Origin 允许/拒绝矩阵、请求头解析（版本 505、畸形 400、obs-fold 400、非法字段名 400）、终止符/token；
  - `worker::tests`（5）：串行调用与结果、busy 超时取消且未执行、panic 转错误且 worker 存活、关闭后调用 Stopped、**关闭置取消标志并让在途调用快速停下（bounded shutdown）**；
  - `tools::tests`（3）：56 个定义 schema/annotations 完备、名字唯一且覆盖任务必需集合、required 字段都在 `properties` 中；
  - `util::tests`（3，macOS；Linux 另有大小写敏感用例）：路径规范化比较（`..`/缺失目标、符号链接文件与符号链接父目录、硬链接、大小写不敏感卷）；
  - `engine::tests`（12）：
    - `wav_flow_edit_markers_history_save_open`：手写 WAV（不依赖外部 ffmpeg）跑 import→add_clip→trim（head/tail/edge→to/错误回滚）→split_clip/split_at_playhead→undo/redo/history→marker→in/out→gain/set_audio→track 开关/track id→定位工具→未支持工具→save/open_project→校验错误；包含负 seek 钳 0 断言；
    - `add_clip_by_path_imports_first_and_chains_its_undo_labels`：按 `path` 的 add_clip 先探测后导入，`undo_labels=[Import, Add to Timeline, Trim]`；
    - `add_clip_validates_before_importing_and_rolls_back_on_failure`：锁定轨/非法 duration 的 add_clip 不导入、不增撤销步；
    - `save_refuses_media_non_project_existing_and_symlink_targets`：保存到素材（`.room` 扩展名的 WAV 素材）、大小写变体（macOS）、符号链接、非工程扩展名、其它已存在 `.room` 全部被拒，工程自身文件可重复保存，素材字节未被改动；
    - `auto_save_target_guard_refuses_media_and_bad_extension`：`--save` 非工程扩展名启动被拒；`--save` 指向媒体文件时自动保存/`save` 均被拒且文件字节不变；
    - `open_project_clears_the_auto_save_target`：`open_project` 后旧 `--save` 目标不再写入，工程自身文件可保存；
    - `export_guard_refuses_project_media_and_symlink_targets`：导出目标命中素材/素材符号链接/以 `.mp4` 命名的工程文件被拒；
    - `clips_sort_by_numeric_track_index_not_track_name_spelling`：A1 在 V 前，V2 在 V10 前（按索引数字，不按字符串）；
    - `dirty_project_needs_force_to_open_another`、`export_of_an_empty_timeline_reports_failure_without_panicking`、`shutdown_saves_a_dirty_project_to_the_auto_save_path`、`helper_parsers_and_json_shapes`（force 打开、空时间线导出失败、shutdown 自动保存、解析器/`payload_duration`/`is_mutating`）；
  - `cli::tests`（2）：项目参数解析、用法错误退出码 2。
- 集成测试：
  - `tests/http.rs`（9）：真实 socket 握手+tools/list+get_project、Host/Origin 拒绝矩阵（重复 Host/Origin 400）、路径/方法/分帧（405+Allow、404、DELETE、chunked 501、TE+CL 400、重复/非纯数字 Content-Length 400、505、畸形请求 400）、431（整块 16 KiB 与单行 8 KiB）/413 限制、JSON-RPC 错误与工具错误路径、8 并发请求串行无错、head 阶段 403 不等请求体、短 busy_timeout、**慢头/慢体共享总 deadline → 408**；
  - `tests/stdio.rs`（4）：真实二进制 stdio 交互（握手、tools/list、get_project、add_marker+自动保存文件内容、get_markers、history undo、未知工具 -32602、坏行 -32700、EOF 退出 0、stderr 日志）、用法错误/`--help` stdout 为空、缺失工程干净失败、**超过 4 MiB 的单行被拒（-32600 too large）后仍能继续 ping 并正常退出**；
  - `tests/flow.rs`（1）：真实 ffmpeg 生成 320×180 2s 带声片段，完整序列 import→add_clip(duration)→split→trim（含链接组断言）→marker→in/out→gain→track 开关→playhead→定位工具→undo/redo/history→delete_marker(s)/set_marker→save（检查 `.room` JSON：4 clips/1 marker）→export（ffprobe h264+aac、1920×1080、≈0.8s）→冲突拒绝→overwrite 成功→export_status→**save 经符号链接指向导出目标被拒、save 到素材被拒**→全部 unsupported/校验错误→open_project 重开；无 ffmpeg 时打印 `SKIPPED`（门禁的 `mcp-smoke` 会因缺 ffmpeg 直接失败，见 §4.1）。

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
| 评审修复后 `wav_flow…` 的 save 到目录断言失败 | 新保存守卫先做扩展名检查，目录路径无 `.room` 扩展名先报扩展名错误 | 用 `folder.room` 目录断言 `is a directory`，另测无扩展名路径报 `.room/.cutplay`；目录/扩展名两种拒绝都覆盖 |
| 评审修复后 `add_clip` 失败路径测试设计调整 | 先校验后导入后，锁定轨/非法时长在改动文档前就被拒 | 断言 `revision` 不变且 `list_media` 仍为 0、后续合法调用仍按 `Import/Add to Timeline/Trim` 链式记录 |
| `util::paths_equal` 首版对“两个存在但不同 inode 的文件”会落到字符串比较 | 在大小写不敏感卷上同一路径的两个硬链接/不同文件需以 inode 为准 | 存在的两个文件若 inode 不同直接返回 false；同 inode（硬链接/符号链接/大小写别名）返回 true；缺失目标才走 canonical 父目录 + 折叠文件名 |

> **提交说明更正**：`f94934f` 的提交信息列了“stdio 有界逐行读取、HTTP JSON-RPC 错误日志、按 path 的 add_clip 测试”四项，但该提交的实际 diff 只有 `protocol.rs`（会话表上限及测试）与 `engine_tests.rs`（会话表测试 + path add_clip 测试）——前两项实现与 add_clip path 支持已在更早的 `6c20bee` 里合入（当时未拆开提交）。按仓库规则不改写已入库历史，在此说明：代码内容以各提交 diff 为准，`6c20bee` + `f94934f` 的并集才是当时声称的改动。

## 5. 给 core-parity 的缺失能力清单（`Editor` / `Project` 公开 API）

按影响从大到小（本次通过现有公开 API 无法实现，MCP 侧已显式 unsupported 或标注限制）：

0. **导出守卫规范化**：`editroom-editor/src/export_job.rs` 的目标检查仍是词法比较（不解析符号链接/大小写变体）；mcp 侧在调用前用 `paths_equal` 做了规范化检查（素材/工程/`--save`），但其它调用方（GUI 导出面板/CLI）仍依赖 editor core，建议 core-parity 把 `export_job.rs` 的守卫也换成同样的规范化比较（本次未改其它 crate）。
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
- **保存守卫策略**：显式 `save` 只允许写新的 `.room`/`.cutplay` 路径、工程自身文件或 `--save` 目标；其它已存在文件（含别的工程文件）一律拒绝（不提供 overwrite 参数）。`--save` 目标每次保存仍过素材/活动导出/目录守卫，若 `--save` 路径与素材重合则自动保存被拒并回 `autosave_error`。`open_project` 切换工程后清除 `--save` 目标（写入旧路径不再发生），之后不带 `path` 的 `save` 只会写新工程自身文件（`"new"` 空工程则报未保存）。
- **保存守卫回滚语义**：`add_clip` 多步失败时的回滚用 `Editor::undo` 恢复文档内容，但公开 API 无法清空 redo 栈或把 dirty 复位；由于改为先校验后导入，正常拒绝路径（锁定轨、非法时长、非法轨道等）不会走到回滚分支。HTTP 单连接 64 上限与 30 s 总请求时限为默认值（`McpServerConfig::max_body_bytes`/`request_timeout` 可调）。
- **多撤销步的工具**：`add_clip`（带 duration）、`trim_clip`（同时 `start`+`end`）、`set_in_out`（同时给 in 与 out）、`delete_markers`（多个）、`set_track`（多个开关）会记录多个 editor 撤销步；结果显式给出 `undo_labels`/`undo_steps`，但「一次调用一步撤销」未满足，受 §5 第 2 条限制。
- **`add_clip` 限制**：只能放到轨道末尾（`start` 必须等于该轨道当前末尾，否则 unsupported）；`source_start` 必须为 0；不能指定换轨音频轨（视频带声时音频固定落在 A1 的同一时间）。
- **`export` 限制**：只走 `Editor::start_export_with` 的 mp4 计划（项目序列尺寸/帧率、H.264+AAC），不支持原版的 format/shape/height/codec/quality/loudness/range_only/reframe 等参数，也不支持非阻塞后台导出（始终等待，`export_status` 只列已完成/失败/取消/超时记录）。超时/关闭会取消后在 5 s 宽限内读取最终结果（完成/取消/失败如实记录；仍未停则记 `cancelling: …` 并报错，下一次导出可能短暂报 busy）。该超时/关闭竞态路径没有确定性单测（依赖真实 ffmpeg 耗时），仅由代码审阅与取消标志的 worker 单测覆盖。
- **`playback` / `set_playhead`**：headless 无音视频输出，`play`/`pause` 只维护 `playing` 布尔状态，`seek` 只移动服务器 playhead（负数钳 0，结果 `clamped:true`）；不驱动真实播放或音频设备。
- **`search_media`**：没有语义标签与转写，只按名称/路径文本匹配；`said` 仅返回 note。
- **`get_frame`/`look_at_media`/`analyze_media`/`get_transcript`/`note_media`/`download_media`/`auto_edit`** 未移植（见 §3.1 与 §5）。
- **端口占用**：与原版不同，`--http` 绑定端口失败直接退出（stderr 报错）而不静默换随机端口；脚本可用 `--port 0` 并解析 stderr 的 `listening on …`。
- **busy 路径**：通过 worker 单测（人为慢 handler）与 protocol 单测覆盖；未用真实慢工具（例如 >15s 导出）在 HTTP 上做端到端 busy 断言。
- **`open_project force: true`** 会丢弃未保存修改（这是显式参数）；`--save` 的自动保存只发生在成功且会改动文档的工具之后及 shutdown，不覆盖 `open_project` 的强制切换。
- **Windows 路径**：`~/` 展开依赖 `$HOME`；未在 Windows 环境验证。
- **CLI `--http` 常驻**：进程靠 SIGINT/SIGTERM 结束（无自定义信号处理）；`--save` 在每次修改后已落盘以保证被杀也不丢改动。

## 7. 门禁与命令结果（评审修复后重跑）

环境：macOS arm64（Darwin 27.2.0），`rustc 1.100.0 (0ef1bc386 2026-11-09)`，`cargo 1.100.0`；所有 cargo 命令 `-j 2`；
使用 **本 worktree 自己的外盘 target 目录** `CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/mcp-parity-311f5fd6`（未使用、未覆盖主仓库或其它 worktree 的 target 目录）。
门禁运行于代码提交 `10d08cf`，当时工作区仅多出本证据提交将纳入的 4 个未跟踪/未提交路径（`docs/evidence/p2/mcp/REPORT.md`、`docs/evidence/p2/mcp/mcp.log`、`scripts/mcp-smoke.py`、`scripts/mcp-smoke.sh`）。

| 命令 | 退出码 | 结果 / 证据 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | 无格式漂移 |
| `cargo clippy --workspace --all-targets -j 2 -- -D warnings` | 0 | 全 workspace 无 warning（含 `editroom-mcp` lib/tests） |
| `cargo test --workspace -j 2` | 0 | 36 个测试二进制，399 passed / 0 failed（其中 `editroom-mcp` 53 个：39 lib + flow 1 + http 9 + stdio 4） |
| `cargo test -p editroom-mcp -j 2` | 0 | 53 passed / 0 failed |
| `scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame` |
| `scripts/api-snapshot.sh --check` | 0 | `public API snapshot is up to date`（已含 `## editroom-mcp`，新增 `paths_equal` 行） |
| `python3 scripts/dup-ledger.py --check` | 0 | `no unlisted duplicates, 1 ledger row(s) valid` |
| `CARGO_JOBS=2 scripts/mcp-smoke.sh` | 0 | `MCP SMOKE OK: 137 checks passed`（默认日志落系统临时文件并打印路径；`MCP_SMOKE_HEAD`/`--head` 注入 HEAD） |
| `MCP_SMOKE_LOG=docs/evidence/p2/mcp/mcp.log CARGO_JOBS=2 scripts/mcp-smoke.sh` | 0 | 同上，日志 `docs/evidence/p2/mcp/mcp.log`（HEAD `10d08cf`，连续两次运行 `diff` 一致） |
| `LOG_DIR=docs/evidence/p2/mcp/gates scripts/gates.sh` | 0 | 10 项子门禁全 0：`build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0`，`GATES GREEN`；汇总 `docs/evidence/p2/mcp/gates/summary.txt`（build 929 s、test 144 s、clippy 470 s，均为从零编本 worktree 依赖） |

备注：
- 证据提交（`docs/evidence/p2/mcp/**` + `scripts/mcp-smoke.*`）位于代码提交 `10d08cf` 之上，不改变被测代码；门禁日志与 `mcp.log` 中的 `HEAD 10d08cf` 即被测代码提交。
- 早先 `6640824` 之前的首轮门禁曾显式共享过主仓库 target 目录以复用依赖；本次评审修复按协调要求改用 worktree 自己的 target 目录重跑全部命令（`gates/summary.txt` 第二行记录实际目录）。

## 8. 独立评审修复记录（ACCEPT WITH CHANGES → 修复）

评审基线：`6640824`（HEAD），修复代码提交：`10d08cf`（本表所用测试名均可在 `cargo test -p editroom-mcp` 中运行）。

### P1（必改）

| 项 | 修复 | 回归测试 |
| --- | --- | --- |
| `save` 可无校验覆盖任意已有文件（源素材/导出物/非工程扩展名） | `Engine::check_save_target` + `util::paths_equal`：显式 `path` 与 `--save` 目标必须 `.room`/`.cutplay`；拒绝目录、任一素材 `path`/`playablePath`、`Editor::active_export().output()`、以及除工程自身文件/`--save` 目标之外的任何已存在文件；`--save` 启动时即校验扩展名与目录，每次自动保存与 shutdown 保存同样过守卫；比较按 dev/ino（存在的文件）或规范化父目录+折叠文件名（缺失目标）；描述与 CLI 帮助同步更新。`export` 目标同样先做规范化检查（见 P2#1）。 | `engine::tests::save_refuses_media_non_project_existing_and_symlink_targets`（`.room` 扩展名的 WAV 素材、大小写变体、符号链接、`.txt`、其它已存在 `.room`、工程自身文件重存）；`auto_save_target_guard_refuses_media_and_bad_extension`；`open_project_clears_the_auto_save_target`；`tests::flow` 中 save 经符号链接指向导出目标与保存到素材；`util::tests::paths_equal_*`（3 个） |

### P2（逐项）

| # | 问题 | 修复 | 测试/说明 |
| ---: | --- | --- | --- |
| 1 | 导出/保存路径守卫词法比较缺口（大小写/符号链接） | `util::paths_equal`（Unix dev+ino 对存在文件、canonical 父目录+macOS/Windows 大小写折叠对缺失目标）；`check_save_target` 与新增 `check_export_target` 在 mcp 侧先做规范化比较；未改 editor 源码，REPORT §5 第 0 条列明 `export_job.rs` 仍为词法比较并建议 core-parity 跟进 | `util::tests::paths_equal_resolves_symlinks_and_hard_links`、`paths_equal_case_folds_on_case_insensitive_volumes`、`export_guard_refuses_project_media_and_symlink_targets`、flow 的 symlink save 用例 |
| 2 | `add_clip(path)` 裁剪失败回滚不完整/校验前已导入 | 改为先用 `probe_asset` 探测（不改文档）→ 校验轨道/类型/锁定/start/source_start/duration → 才 import+append+trim；任一步失败用 `rollback_steps` 按本次已记录步数 undo 恢复内容 | `engine::tests::add_clip_validates_before_importing_and_rolls_back_on_failure`（锁定轨/非法 duration 后 revision 不变、库仍为空）；`add_clip_by_path_imports_first_and_chains_its_undo_labels` |
| 3 | `Worker::shutdown` 可能被在途导出阻塞最长 600s；`McpServer::shutdown` 无效 active 读取 | `WorkerHandler::cancel_flag`：`Engine` 暴露 `shutdown` 标志，`Worker::shutdown` 先置位再排队 Shutdown，导出等待循环见标志即 `job.cancel()` 并读最终结果；shutdown 等 ack ≤10 s、通过 join 线程等 ≤5 s，超时只记日志；删除 `active` 无效读取与字段 | `worker::tests::shutdown_sets_the_cancel_flag_so_an_inflight_call_stops_quickly`（<3 s）、`calls_after_shutdown_are_stopped`；正常的 `server.shutdown()` 路径由各集成测试覆盖 |
| 4 | HTTP 慢连接无总时限；重复 Origin；Content-Length 非纯数字 | `handle_connection` 计算一次 `deadline = now + request_timeout`（默认 30 s，`McpServerConfig` 可配），head/body 每次读取都按剩余预算设超时（`read_some`）；重复 Origin `400`；`Content-Length` 仅纯数字且重复（同/异值）一律 `400`；过长的请求头行 431 仍生效（`MAX_LINE_BYTES`） | `tests::http::slow_or_trickling_requests_hit_one_total_deadline`（408 慢头+慢体）、`host_and_origin_must_be_loopback`（重复 Host/Origin 400）、`methods_paths_and_framing`（+2、重复 CL 同/异值 400）、`oversized_headers_and_bodies_are_refused`（整块 16 KiB 与单行 8 KiB 431） |
| 5 | `export` 超时竞态与状态记录不实 | 超时/关闭：`job.cancel()` 后在 5 s 宽限内轮询 `is_finished()`，读 `ExportJob::result()` 的最终结果决定状态（`Ok`→`done` 并附 note；`Err` 含 cancel→`cancelled: timeout` / `cancelled: shutdown`，否则 `failed`；仍不停→`cancelling: …` 并如实报错）；`finish_export_ok`/`report_parts` 统一记录与返回 | 代码路径由 `export` 正常/失败/冲突/overwrite 用例覆盖；超时竞态本身无确定性单测（真实 ffmpeg 耗时不可控），已在 §6 列为未验证项；取消标志由 worker 单测覆盖 |
| 6 | `--save` 在 `open_project` 后不重置 | `open_project` 成功后 `self.auto_save.take()`，结果附 `auto_save_cleared`；之后不带 path 的 `save` 只写新工程自身文件或报未保存；CLI 帮助/工具描述更新 | `engine::tests::open_project_clears_the_auto_save_target`（旧目标不再产生文件、新工程自身文件可保存） |
| 7 | 测试缺口：stdio 超长行、重复 CL、408、431 行超长、重复 Origin；flow SKIPPED 可见性 | 新增 4 类 HTTP 用例与 stdio 4 MiB 超长行用例；`scripts/mcp-smoke.sh` 启动前检查 ffmpeg（缺失直接失败），`tests/flow.rs` 无 ffmpeg 打印 SKIPPED 跳过；报告说明门禁不会在无 ffmpeg 时静默通过 | `tests::stdio::stdio_bridge_refuses_an_oversized_line_and_keeps_serving`；上述 http 用例；`scripts/mcp-smoke.sh` ffmpeg 检查 |
| 8 | 文档：unsupported 规范名数、mcp.log HEAD/默认路径、绝对路径提示、负 seek、数值轨道排序、提交信息不符 | 规范 unsupported 名数为 **10**（+3 别名=13 定义）；`scripts/mcp-smoke.py` 默认日志写系统临时文件（打印路径），`MCP_SMOKE_LOG` 指定证据路径，`HEAD` 行由脚本运行时注入、`MCP_SMOKE_HEAD` 可覆盖并在日志头说明；工具描述/报告写明路径解析为绝对路径；负 seek 钳 0 并返回 `clamped`（`set_playhead`/`playback`）；`compare_clips` 按数值轨道索引排序；报告 §4.3 说明 `f94934f` 提交信息与 diff 不符之处 | `engine::tests::wav_flow_edit_markers_history_save_open`（负 seek）、`clips_sort_by_numeric_track_index_not_track_name_spelling`、`smoke` 137 项（含负 seek/保存守卫断言） |

## 9. integration-parity 更新（Wave-2 接通，2026-12-18）

> 本节由 `team/integration-parity` 追加，**取代** §1/§3.1/§3.2 中此前标为 `unsupported` 的条目（历史记录保留）。
> 代码提交 `18fc2d0`；测试 `cargo test -p editroom-mcp` 53 passed；冒烟 `scripts/mcp-smoke.py` **183 checks PASS**（`mcp.log` 已重出）。

### 9.1 工具集变化

- `tools/list` 定义数 **62**（原 56 + 6 个新定义：`set_speed_ramp`、`reverse_clip`、`add_track`、`set_sequence`、`set_effects`、`set_transform`）；
  **没有**整工具恒返回 `unsupported` 的规范名了。
- 新接通（engine.rs 位置见 integration REPORT §4）：`get_grade` / `set_grade`（typed `ColorGrade`）、`add_transition` / `set_transition`、
  `set_speed`、`duplicate` / `duplicate_clip`（可选 `start`）、`detach_audio`、`freeze_frame`、`add_text` / `add_title`、`reverse_clip`、
  `add_track`、`set_sequence`、`set_speed_ramp`、`set_effects`（eq/voiceIsolation/mask/greenScreen/dropShadow/hueSaturation/levels/grain）、
  `set_transform`（含 rotation/opacity 于 `transform.other`）；`set_in_out` 改为 `Editor::set_in_out` 单步撤销；`add_clip` 支持任意
  `start`/`source_start`/`duration`（帧对齐、重叠按 `resolve_overlaps` 裁让、1 个 undo 步 + 需要时的 Import 步）；`move_clip`/`move_clips` 同轨移动。
- 原版 45 工具状态更新：✅ 25、◐ 7（`move_clip` 仅同轨换轨 unsupported、`set_audio` fade 不支持、`playback` 无输出、`export` 仍走旧 P1 导出、
  `search_media` 仅文本、`set_marker` 不支持改既有 marker/color、`set_track` 不支持 label/gain）、✘ 13 未列入 tools/list：
  `download_media`、`analyze_media`、`get_transcript`、`look_at_media`、`note_media`、`get_frame`、`set_captions`、`remove_range`、`list_looks`、
  `auto_edit`、`set_title_style`、`add_solid`、`set_solid_color`（原因同 §3.1：缺联网/analysis 依赖/捕获渲染/删除范围语义/静帧合成未接（本轮已提供
  `Editor::render_preview_at` 但尚未包装成工具）/magic 规划器未接/无对应编辑 API）。
- 受限行为：`set_grade` 对非 video/image 报错（不静默）；`set_effects` 只写模型字段（渲染面未实现的效果见 render REPORT）；`set_transform` 拒绝 Text 剪贴；
  `add_clip` 的 duration 超媒体/负 start/锁定轨在改文档前拒绝并回滚 Import；`add_text` 默认 track=V1、start=0、duration=3。
- 安全守卫未放松：Host/Origin、路径规范化、保存/导出目标守卫、busy/超时/关闭取消逻辑不变；`export` 仍用标准化路径检查并等待完成。

### 9.2 测试与证据更新

- `engine_tests.rs`：`wav_flow_edit_markers_history_save_open` 的 add_clip 断言更新为任意 start/source_start 成功 + 单步撤销，并新增 grade/get_grade、
  duplicate、detach_audio、freeze_frame（audio 被清晰拒绝）、add_text/add_title、set_speed、set_transition、set_speed_ramp、set_effects、set_transform、
  reverse_clip、add_track、set_sequence 的成功/校验断言（每项后 undo）；`add_clip` 相关旧断言（`Trim` 步、非末尾 start unsupported）更新。
- `tests/flow.rs`：旧 unsupported 段改为成功调用 + undo 断言（set_grade/get_grade、duplicate、detach_audio、freeze_frame、add_text、set_speed、
  add_transition、set_transform、set_effects、reverse_clip、add_track、set_sequence、任意 start/source_start 的 add_clip）；`add_clip` 限制时长改为 1 个撤销步。
- `scripts/mcp-smoke.py`：REQUIRED_TOOLS 加入 5 个新名；HTTP 序列把旧 unsupported 断言改为 set_grade/get_grade/move_clip/move_clips/13 个新工具成功 + undo，
  `add_clip` 任意 start/source_start 成功 + undo，超长 duration 错误路径；stdio `add_clip` 断言 undo_steps 从 2 改为 1。评审修复后补充原版 schema 调用、未知参数错误、look 校验、zoom/animation、默认 add_text 不裁 V1、unsupported_effects 等断言，**210 checks PASS**（`mcp.log` HEAD `7bfc757`）。

### 9.3 评审修复（ACCEPT WITH CHANGES，2026-12-18，提交 `7bfc757`）

- **未知参数**：`engine.rs::validate_known_args` 在每个 `tools/call` 前按 `tools/list` 的 `inputSchema.properties` 校验，未声明的顶层参数一律报错
  `unknown argument 'x' for tool '…'; allowed arguments: …`（不再静默丢弃造成假成功）；嵌套 effect 对象由 `reject_unknown_keys` 校验。
- **`set_transform`**：按原版 `MCPTools.swift:1309-1520` 重写 schema 与实现：`clip_id, scale(0.05...10), x/y(±5), focus_x/focus_y,
  zoom(in|in_out|out|off), zoom_from, zoom_seconds, zoom_start, zoom_smooth, x_move/x_from/from_focus_x/x_seconds/x_start/x_smooth,
  y_move/... , reset(别名 remove)`；经 core `ClipTransform` 的 `ZoomMove`/`AxisMove` 存储（`starter`/`fit`/`clamp_offsets`）；title/audio 明确报错。
- **`set_effects`**：按原版改为 `clip_id` + 顶层 `voice_isolation/equalizer/hue_saturation/levels/mask/blend/grain/green_screen`，每项支持对象 / `false` / `{remove:true}`，
  未知字段与未知 blend/preset/range/screen 报错，数值范围钳制同原版；声音效果落到 audio clip 或 video 的 linked audio clip；
  render 未消费但已存进模型的 `mask/green_screen/hue_saturation/levels/grain` 在结果 `unsupported_effects` 中列出并附 `note`（不暗示已渲染）。
- **`set_speed_ramp`**：按原版改为 `clip_id, speed, from, to, ease(0.4), around(1), remove`；文件秒→points 换算、`Project::set_ramp`（sticky=false）与
  `retime` 清 ramp；`remove` 无需 speed；区间外/无 from/to 明确报错。
- **`set_grade`**：补 `shadows_level/midtones_level/highlights_level`（±100 clamp）与 `look_expects(log|rec709)`；`look` 校验内置名或 `.cube`
  文件存在且含 `LUT_3D_SIZE`/`LUT_1D_SIZE`（缺失报 `No file at …`，未知报 `No look called …`）；非 video/image 报错同原版措辞。
- **`add_text`/`add_title`**：无 `track` 时取 V1 之上第一个空闲视频轨，否则同一 undo 步新建轨；只有显式 `track` 才裁让；start/duration 帧对齐，
  duration 做 `MIN_CLIP`/一帧校验；回归 `default_add_text_never_trims_v1_and_image_durations_are_not_capped_to_five_seconds`（V1 0–10 s 默认 add_text 不改 V1，显式 V1 裁成 7 s）。
- **`add_clip`**：图片 duration 上限 3600 s（默认 5 s）、`source_start` 对图片归 0；MCP 小项：`add_track` 的 label 同一步 undo、清理死代码。
- 测试/证据：`cargo test -p editroom-mcp` 54 passed；`scripts/mcp-smoke.py` 210 checks PASS（`mcp.log` 已重出，HEAD `7bfc757`）。

## 10. Wave 3 C 更新（2026-12-18，分支 `team/mcp3c`）

> **本节取代** §1/§3.1/§9.1 中关于「13 个原版工具未列入 / 7 个受限项 / 62 工具」的旧状态。
> 代码：`24bd6cc`（工具+受限项+合成导出选项）、`a9d3aaa`（mcp-smoke 扩展）；证据：`docs/evidence/p2/wave3-mcp-export/`
> （长工程导出内存）、本目录 `mcp.log`（336 checks PASS）、`docs/evidence/p2/GATES-INDEX.md`（门禁索引）。
>
> 测试：`cargo test -p editroom-mcp` = **75 个测试全绿**（lib 61 + flow 1 + http 9 + stdio 4；`engine_tests.rs` 新增
> Wave 3 C 工具/受限项/评审修复测试与 download 7 个新单测）；
> `cargo clippy -p editroom-mcp -p editroom-media --all-targets -- -D warnings` 干净；`scripts/mcp-smoke.sh` **336 checks PASS**。

### 10.1 工具集覆盖（原版 45/45 全部接通）

`tools/list` 定义 **77** 个（64 个既有 + 13 个原版工具；含任务别名 `add_title`/`duplicate_clip`/`set_transition`/`save_project` 等）。
原版 45 工具：**✅ 38 + ◐ 7 全部完成（本节起均为 ✅；仅保留下述诚实限制项）**；无整工具 `unsupported`。

| # | 原版工具 | 本节状态 | 实现要点 / 复用（file:line） |
| ---: | --- | --- | --- |
| 4 | `download_media` | ✅ 设置门控 | `engine.rs::tool_download_media` + `download.rs::fetch/record_source`；复用 `editroom_media::probe`（`crates/editroom-media/src/probe.rs:101`）验音频 ≥1 s、`Editor::import`（`crates/editroom-editor/src/document.rs:288`）。**只认设置键 `mcp.allowDownload`**（`settings.rs::allow_download`，热加载，无任何 env 开关）；默认关时工具报错说明。只允许 https，明文 http 仅 loopback；`text/*`/html/json 拒绝；2xx、≤200 MiB（流式写 `.part` 超限截断）、120 s 总超时、≤5 重定向；落盘在项目/`--save` 旁的 `Downloaded Music/`（否则设置文件旁），拒绝符号链接/非目录文件夹，文件名清洗/去重、canonicalize 后必须直系落在该文件夹；`Sources.txt` 记录来源/页面/许可；导入成功后才返回 asset。 |
| 5 | `analyze_media` | ✅（视频模型项降级） | `analysis.rs::analyze_audio`：`editroom_media::decode_audio_stereo`（`media/audio.rs:88`）→ `editroom_audio::detect_beats`（`beat.rs:52`）/ `measure`（`loudness.rs:102`）；`analyze_video`：`editroom_media::filmstrip`（`video.rs:605`）统计场景切换/亮度，最佳时刻/人脸/美学无内置模型→`unavailable` + 原因（不伪造）。 |
| 6 | `get_transcript` | ✅（需本地 CLI） | `analysis.rs::transcript`：`WhisperCli::discover`（`analysis/whisper_cli.rs:184`，读 `analysis.*` 设置）→ `TranscriptStore::transcribe`（`store.rs:64` 缓存）→ sentences/pauses/words；无 CLI/模型/关闭时 `status: unavailable` + note。 |
| 7 | `look_at_media` | ✅ | `analysis.rs::contact_sheet_jpeg` 复用 `editroom_analysis::contact_sheet`（`contact_sheet.rs:89`）；返回 MCP **image(JPEG) + text** 两个 content block（同原版，见 §10.4）；音频报错指向 analyze_media。 |
| 8 | `note_media` | ✅ | `analysis.rs::save_note/load_note` 复用 `editroom_analysis::JsonCache`（`cache.rs:115`）+ `default_cache_dir`（`cache.rs:37`，受 `analysis.cacheDir` 设置控制）；按 asset 路径 FNV 键存本机，`list_media` 回填 `notes`。 |
| 9 | `get_frame` | ✅ | `engine.rs::tool_get_frame` 复用 `Editor::render_preview_at`（`crates/editroom-editor/src/preview.rs:98`，合成后的画面：调色/LUT/转场/文字/叠加）→ `analysis.rs::frame_png`（缩放长边 640，PNG base64）；返回 **image(PNG) + text** block；`preview_notes()` 附到 note。 |
| 12 | `move_clip` | ✅ 跨轨 | 复用 `Editor::move_clips_with` + `MoveOptions.track_delta`（`editor/document.rs:832`、`project/ops.rs:31,566`）；同类型轨之间、链接音频随同索引迁移；start 帧对齐；跨类型轨报错。`move_clips` 同步支持同一 `track_delta`/delta 组。 |
| 16 | `set_captions` | ✅（转写缺失降级） | 复用 `Project::add_captions/remove_captions/remove_caption_track/set_caption_text`（`project/ops.rs:1667,1693,1719,1728`）、`CaptionLayout::blocks`（`captions.rs:335`）、`TranscriptStore::cached/transcribe`；完整风格字段（size/position/highlight/color/highlight_color/outline/outline_color/shadow*/align/x/reveal/hidden/font/bold/tracking）、`edit` 以时间找 block 生成 fix；无转写时保留样式/flag 并给 `note`（不伪造 captions 文本）。无 `clip_ids` 语义：**首次创建 caption track 时**默认给「说话的人」的 clip 上字幕，之后无 `clip_ids` 只改样式/编辑现有轨道（描述与实现一致，测试断言不重新加目标）。 |
| 19 | `remove_range` | ✅ | `engine.rs::tool_remove_range` 复用 `Project::ripple_remove`（`project/ops.rs:751`），跨轨切边界并合拢；单 undo 步 label `Ripple Delete`；locked 轨跳过，全锁报错。 |
| 21 | `list_looks` | ✅ | `editroom_project::grade::BUILT_IN_LOOKS`（`grade.rs:170`）。 |
| 22 | `set_audio` | ✅ fade 曲线 | `engine.rs::tool_set_audio` 单 undo 步写 gain/fade/curve（clamp -60..12、fade 钳到 clip 时长、`clamp_fades` 与 `Project::set_fades` `ops.rs:422`/`Editor::set_fade` `document.rs:1280` 同语义）；`fade_in_curve/fade_out_curve` ∈ linear/easeIn/easeOut/smooth（`FadeCurve` `effects.rs:17`），非法报错。 |
| 26 | `playback` | ✅ 输出状态 | 除 play/pause/seek（负值钳 0）外，返回 `audio_output`：`editroom_media::default_output_device()`（新公开函数，`media/audio.rs`：cpal 默认输出设备名/采样率/声道；`available:false, reason` 当无设备）与 `video_backend:"software"`；注明 headless 不实际出画出声。 |
| 28 | `auto_edit` | ✅ | `engine.rs::tool_auto_edit` 复用 `AutoPlanner::decide`（`magic/planner.rs:1298`）→ `Choreographer::choreograph`（`1422`）→ `plan_from_edits`（`draft.rs:1068`）→ `editroom_magic::apply_plan`（`apply.rs:77`，经 `Editor::apply_project` 单 undo 步）；库里有 ≥8 s 音频时自动加音乐床（MusicChoice::Add）；返回 project + `plan` 摘要。 |
| 30 | `export` | ✅ 合成导出 + 选项 | 见 §10.2。 |
| 32 | `search_media` | ✅ 内容搜索+降级 | `analysis.rs::search` 复用 `SearchIndex`（`analysis/search.rs:103`）、`TranscriptStore::cached`、`TagStore::cached`、`ExternalCmdTagger::discover`（`tags.rs:537`）、`Transcript::occurrences`、`Transcript::says`；`shows` 匹配场景 tags、名称、**资产路径/可播放路径**与 **cached 转写**（`transcript_mentions_all`，每个查询词都要在转写里按前缀规则命中），`matched_in` 标 `scene tags`/`name`/`path`/`transcript`；`said` 查 cached 转写 occurrences；tagger/whisper 不可用或关闭时 `degraded:true` + `note`（含 `semantic scene tags unavailable (...)` / `transcripts unavailable (...)`，说明只匹配名称、路径与 cached 转写）；`query` 作为 shows 别名，空参数报错。 |
| 33 | `set_marker` | ✅ 改/颜色 | `engine.rs::set_marker_common` 复用 `Editor::apply_project_change`（`editor/document.rs:706`，单 undo 步）直接写 `Marker{time,name,tint}`；六色全支持（`MarkerTint` `model.rs:117`），`marker_id` 可改 time/name/color，新 marker 帧对齐+半帧重复校验、默认名 `Marker N`；`add_marker` 同步支持颜色。 |
| 38 | `set_title_style` | ✅ | 单/多 title 同 undo 步（label `Title style`）；复用 `TextStyle/TextOutline/TextShadow`（`project/text.rs`）与 `apply_project_change`；支持 text/font/size/bold/color/x/y/outline*/shadow*/tracking 及 clamp；`clip_json` 输出 `style`（font/size/bold/color/x/y/tracking/outline/shadow），`clip_json` 对 solid 输出 `color`。未用 `Editor::set_text_style`（`document.rs:1321`）因它一次只收一个 clip 且直接替换整份 TextStyle。 |
| 43 | `set_track` | ✅ label/gain | 复用 `apply_project_change` 单 undo 步 + `Track::rename`（`model.rs:249`）；label（空清除）、hidden（仅 video）、muted、solo（仅 audio）、locked、gain_db（clamp -60..12），至少给一项。`track_details` 输出 label/gain_db。 |
| 44 | `add_solid` | ✅ | 复用 `ClipKind::Solid` + `Rgba` + `apply_project_change`；color 默认黑、start/duration 帧对齐/最小长度校验、默认首个空闲未锁视频轨（否则同一步新建轨）、显式轨道 resolve_overlaps。未用 `Project::add_solid_clip`（`ops.rs:1294`）因它固定 5 s@playhead 且无颜色/轨道参数。 |
| 45 | `set_solid_color` | ✅ | 校验 solid+未锁轨后 `apply_project_change` 写 `Clip.color`；hex 解析 `#RRGGBB`/缺省 `#` 均接受（如 `#1A1A1A`），非法报 `Colors are hex, like #FF4A1C.`。 |

### 10.2 导出（合成导出 + 全部导出选项）

- `engine.rs::tool_export` 改走 `Editor::start_composed_export`（`crates/editroom-editor/src/composed.rs:219`）+
  `ComposedExportOptions::from_settings`（`composed.rs:110`）；视频容器 mp4，编码器走允许列表（`h264_videotoolbox` → `libopenh264`，
  不链接 GPL x265/x264）。选项：`path`（脚本直接指定路径，扩展名校验）、`name`（工程导出名/标题，自动去重与
  `exportDir`/工程旁/`--save` 旁/Movies/设置目录）、`format`（`video`→mp4，`audio`→WAV）、`shape`（original/vertical/square/portrait）、
  `height`（144..4320，整数）、`codec`（h264；hevc 明确报不可用）、`quality`（high/web，接受并回显）、`include_audio`（默认 true）、
  `loudness`（−40..−5 LUFS，交给 DSP 两遍归一化+true-peak 限幅并回报实测 LUFS/dBTP）、`range_only`（使用 set_in_out 区间，
  无区间报错）、`reframe_x/reframe_y`（0..1 钳制，裁剪中心）、`wait`（默认 true 等完；false 立即返回 `started`，`export_status`
  轮询更新进度/完成）、`overwrite`、`timeout_seconds`（1..600，超时取消并读最终结果）。
- `format: "audio"`：`editroom-export` 的 `audio_render_plan` + `render_audio` + `write_wav_f32`（48 kHz 立体声 32-bit float WAV，
  同 DSP 混音/响度/限幅）；返回 `ffprobe`、`loudness_lufs`、`true_peak_dbtp`、`audio_mix{normalized,gain_db,limit_db}`，
  并标明 `synchronous: true` / `timeout_applied: false`；`wait: false` 明确拒绝，`timeout_seconds` 不适用；视频专用参数
  （shape/height/codec/quality/reframe_x/reframe_y）被忽略并列入 `settings.not_applied`。
- `settings` 回显只含生效字段；给 `quality` 时列入 `not_applied: ["quality"]`（合成导出当前用编码器默认码控）。
  导出 `name` 把 `/`、`\`、`:` 与控制字符替换成 `-`，并断言最终路径 parent 仍在导出目录内。
- 守卫不变：`check_export_target` 规范化比较拒绝工程文件/素材/`--save` 文件/符号链接；存在目标需 `overwrite`；失败/取消记录到
  `export_status`；shutdown 取消在途导出。
- 限制（诚实记录）：**HEVC 导出不可用**（合成导出只允许 H.264；产品禁 GPL x265/x264）；`quality` 仅回显并列入
  `settings.not_applied`，合成导出使用编码器默认码控（`ExportSettings::video_bitrate` 未接入 ffmpeg 参数）；HDR 工程与
  非 mp4/wav 容器（mov/mkv/webm）仍不支持；视频 `wait` 缺省为 true 以保持本服务器既有客户端契约（原版缺省立即返回）；
  audio 导出同步、拒绝 `wait:false` 且不应用 `timeout_seconds`。
- 长工程实测见 `docs/evidence/p2/wave3-mcp-export/REPORT.md`：1 h×3 视频轨（64×36@1fps，3600 帧）峰值 11.4 MiB / +1.2 MiB /
  1.88 s（并发负载 load≈9.9 下）；**带可听音频轨的内存不随时长受控**（60→300 s 增量 83.7→391.3 MiB，比值 4.68；2 轨 300 s
  +666.2 MiB，外推 1 h 双轨 +7.8 GiB），已知技术债「长工程内存随 PCM 线性增长」，建议改分块流式混音。

### 10.3 安全与测试

- **行为开关只认文件设置**：`mcp.allowDownload`（默认 false）由 `editroom-settings` 热加载，无环境变量开关。评审 P1-2 裁决后
  **`set_setting` 白名单只允许写 `mcp.port`**；`mcp.allowDownload` 只能由设置文件 / Settings 面板改（冒烟直接改写隔离的
  `EDITROOM_SETTINGS_PATH` 文件验证 off→on→off 热加载，并断言 `set_setting mcp.allowDownload` 被拒绝）。
  `EDITROOM_SETTINGS_PATH` 只是文件位置（冒烟测试用来隔离到临时目录）。
- **外部输入校验**：URL scheme/host/长度/控制字符；重定向手动 ≤5 跳且每跳用同一规则重校验（仅 https 或 loopback http；
  https 目标为字面 loopback/私有/链路本地/唯一本地地址或 DNS 解析到这些地址一律拒绝 —— SSRF/明文降级防护）；响应状态/
  Content-Type/大小上限/整体超时/超时清理 `.part`；落盘 canonicalize 父子关系 + 文件夹非符号链接；`Sources.txt` 拒绝符号链接
  （`symlink_metadata` + Unix `O_NOFOLLOW`）并清洗控制字符/换行；字段限长；文件名清洗；asset/clip id UUID 校验；所有数值
  有限性与范围校验；未知参数由 `validate_known_args` 拒绝（每个新工具都声明 schema）。
- 日志 stderr；stdout 协议纯净（冒烟断言 http stdout 0 bytes、stdio 回包换行 JSON）。
- 冒烟扩展（`scripts/mcp-smoke.py`，日志 `docs/evidence/p2/mcp/mcp.log`）：设置隔离；13 新工具成功+负向；
  7 受限项成功+负向；本地回环 IPv4/IPv6 HTTP 测试服务器；直接写设置文件验证 `mcp.allowDownload` 关→开→关热加载、
  `set_setting` 拒绝 allowDownload/接受 mcp.port；重定向到远程明文/私有 https、web 页、超大 Content-Length、短音频、非音频拒绝；
  符号链接 `Sources.txt` 拒绝并回滚导入与下载文件；导出 WAV（含 `not_applied`）/命名清洗/竖屏 range/后台 wait=false 与全部负向参数。
- 单元/集成测试：`crates/editroom-mcp/src/engine_tests.rs` 新增 `wave3_tools_validation_notes_captions_titles_solids_and_auto_edit`
  （无外部 ffmpeg 二进制即可跑：手写 2 s WAV、image crate 生成 PNG、solid 合成帧、auto_edit 图片 cut、全部失败路径）；原有
  `set_audio`/`set_track`/marker 旧 unsupported 断言更新为新行为断言。

### 10.4 协议内容块

`protocol.rs::tool_success` 新增：payload 带 `__mcp_content`（MCP content block 数组）时直接作为 `result.content` 返回（`isError:false`），
用于 `look_at_media`（`[{type:image,mimeType:image/jpeg,data},{type:text,text}]`）与 `get_frame`
（`[{type:image,mimeType:image/png,data},{type:text,text:"Frame at Xs."}]`），与原始 `MCPTools.swift` 一致；其他工具仍是文本 JSON（不变）。

### 10.5 未验证 / 风险

- 真实 whisper/CLIP 模型路径：本路只用关闭 provider 的降级路径验证（真实模型运行归 Wave 3 D）；`set_captions` 的
  `edit` 成功路径需要 cached/可用转写（单测/冒烟只覆盖「无转写时 No caption at」负向与样式/flag 成功路径）。
- `download_media` 未访问公网（仅回环 IPv4/IPv6 测试服务器；https 远端未实测；外网下载是否允许由 Owner 配置 `mcp.allowDownload` 决定）。
- https 目标在请求前解析 DNS 并拒绝 loopback/私有/链路本地/唯一本地地址；DNS 重绑定（检查与 ureq 实际连接之间地址变化）未覆盖，
  已在 `download.rs` 模块文档写明限制。
- `analyze_media` 视频的 best_moments/faces/aesthetics 仅 `unavailable` 标注（无内置模型）。
- `export` HEVC/quality 码率/HDR 等限制见 §10.2；长音频内存见 §10.2 与 wave3-mcp-export REPORT。
- 长工程视频实验是 64×36@1fps 缩放（3600 帧），不代表 1080p30 耗时；完整 1 h 多轨音频未实跑（线性外推）。


### 10.6 独立评审修复（ACCEPT WITH CHANGES，2026-12-18）

独立评审结论 ACCEPT WITH CHANGES；已在本路 worktree 修复并提交，未合并。逐项：

- **P1-1 重定向 SSRF/明文降级**：`download.rs` 改为 `ureq` `redirects(0)` 手动跟随 ≤5 跳；每跳解析 `Location`（`url::Url::join`）
  并应用与初始 URL 相同的 `validate_parsed_url`：仅 `https` 或 loopback `http`；`https` 目标为字面 loopback/私有(RFC1918)/
  链路本地/唯一本地/组播/未指定/文档地址或 DNS 解析到这些地址一律拒绝；非法跳/超 5 跳报错。新增单测：302 → 远程明文 http
  （断言只请求回环一跳、错误为 redirect refused、不连接目标）、302 → 私有 https、重定向环 6 次请求后报 Too many redirects；
  冒烟加 IPv4 回环 302 负向（`/redirect`、`/redirect-private`）。DNS 重绑定未覆盖已在模块文档与 REPORT 写明。
- **P1-2 下载闸门不可由 MCP 自开**：`settings.rs::WRITABLE_KEYS` 移除 `mcp.allowDownload`，`set_setting` 仅可写 `mcp.port`；
  `get_settings` 仍只读回显 allowDownload（附 `writable:false`）；工具描述/错误信息更新；单测改为断言 set_setting 拒绝
  allowDownload、接受 mcp.port、直接改设置文件可热加载 off→on→off；冒烟改为直接写隔离设置文件热加载并断言 `set_setting
  mcp.allowDownload` 被拒绝。`docs/SETTINGS.md` 同步，删旧待办行并修错字。
- **P2-1 Sources.txt 安全与顺序**：`record_source` 先 `symlink_metadata` 拒绝符号链接/非普通文件，Unix 打开带 `O_NOFOLLOW`；
  各字段 `sanitize_field` 清洗控制字符/换行并限长 2000；`engine.rs` 改为先 import 成功再写 `Sources.txt`，写失败则
  `undo` 导入并删除下载文件（回滚）；单测覆盖符号链接拒绝与字段清洗；冒烟覆盖符号链接 Sources 拒绝 + 回滚（文件/库均无残留）。
- **P2-2 IPv6 `[::1]:port`**：改用 `url::Url` 解析（新增 workspace 已有 pinned `url = "=2.5.9"` 直接依赖，零新 crate），
  单测覆盖 `http://[::1]:8080/x.wav` 接受与 `https://[::1]`/`[fe80::1]` 拒绝；冒烟起 IPv6 回环测试服务器下载成功。
- **P2-3 `search_media` shows**：新增资产路径/可播放路径匹配与 cached 转写匹配（`transcript_mentions_all`，所有词都在转写里
  命中），`matched_in` 标 `path`/`transcript`；note 改为 "matched names, paths and cached transcripts only"；单测覆盖路径命中
  （`engine_tests::search_media_shows_matches_paths_and_reports_degradation`）与纯函数 cached 转写匹配
  （`analysis::tests::cached_transcript_show_words_match_every_word`）。
- **P2-4 audio 导出 `wait:false`/timeout**：`format: audio` 明确拒绝 `wait:false`；`timeout_seconds` 不应用并在响应标
  `synchronous:true, timeout_applied:false`，schema/工具描述与本节同步；单测 + 冒烟负向覆盖。
- **P2-5 settings 回显 / schema**：视频回显只在给 `quality` 时回显并列入 `not_applied:["quality"]`；audio 回显只含
  format/loudness/range_only/include_audio，忽略的视频字段列入 `not_applied`；schema 注明 quality 当前不生效、audio 忽略
  视频项；单测与冒烟断言 `not_applied`。
- **P2-6 导出 name 清洗**：`sanitize_export_name` 把 `/`、`\`、`:`、控制字符替换为 `-`，空/点名称变 `Untitled`；命名后断言
  `parent()==folder`；单测 `helper_parsers_and_json_shapes` + 冒烟名称含 `/ : \` 最终落在工程目录。
- **P2-7 `set_captions` 无 clip_ids 语义**：保持与原始一致的「首次创建 caption track 时默认目标、之后只改样式/编辑」，工具描述
  与 REPORT 明写；单测/冒烟断言无 clip_ids 只改样式且 `clip_ids` 不变。
- **文档**：`docs/SETTINGS.md`、`docs/evidence/p2/GATES-INDEX.md`、`scripts/mcp-smoke.py` docstring、工具描述（move_clip 跨轨、
  set_setting、search_media、export、set_captions、download_media）更新；`docs/api/PUBLIC-API.md` 仅 `WRITABLE_KEYS` 签名
  随白名单缩减更新（`url`/`libc` 已是 lock 内依赖）。
- **复跑结果**：`cargo test -p editroom-mcp -j 2`（lib 61 + flow 1 + http 9 + stdio 4 = 75 个测试全绿；新增 download 7 个单测、
  analysis 1 个、engine_tests 2 个、settings 1 个 = 11（lib 50→61，总 75））；`cargo fmt --all -- --check` 干净；`cargo clippy -p editroom-mcp -p editroom-media --all-targets
  -j 2 -- -D warnings` 干净；`scripts/mcp-smoke.sh` 重新生成 `docs/evidence/p2/mcp/mcp.log`（**336 checks PASS**）；
  `scripts/api-snapshot.sh --check` 与 `python3 scripts/dup-ledger.py --check` 通过。
