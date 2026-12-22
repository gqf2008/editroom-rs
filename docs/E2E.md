# E2E 自动化与播放指标

本文件说明两条自动化证据链的用法与口径（对应 `docs/FULL-PARITY.md` §9）：

1. **交互 E2E**：`editroom-app --script` 在离屏窗口里驱动真实的 `Workspace`
   （按键/命令/时间线拖拽/检查器/Magic/导出），`scripts/e2e-p2.sh` 是标准脚本。
2. **播放质量指标**：`crates/editroom-media/examples/player_bench.rs` +
   `scripts/playback-metrics.sh`，采集 `PlayerStats`（frames decoded/shown/late、
   audio underruns、lateness p50/p95/max）。

证据都在 `docs/evidence/p2/e2e/`，结论与数字见 `docs/evidence/p2/e2e/REPORT.md`。

## 1. 前提与构建

- macOS + Metal 工具链、FFmpeg/ffprobe（AGENTS.md §11）。GPUI 的离屏抓帧走
  `Window::render_to_image`，因此 app 必须以 `--features evidence` 构建；
  没有该特性时 `--script` / `--capture` 明确报错。
- 测试素材生成到 `.media`（git-ignored，不入库）：
  `scripts/gen-test-media.sh`（共享测试片源）或 `scripts/gen-demo-media.sh`
  （`--demo` 壳用的 7 段 1080p/480p 片源）。
- cargo 一律带 job 上限（本仓库用 `CARGO_JOBS=4`），构建产物经
  `scripts/lib/target-dir.sh` 落在仓库外的 per-worktree target 目录。
- 退出码是唯一权威；E2E/app 日志写 stderr，stdout 保持为空（`e2e-p2.sh` 断言
  `stdout bytes: 0`）。

## 2. 交互 E2E：`--script`

### 2.1 调用方式

```bash
cargo build -p editroom-app --features evidence -j 4
<target_dir>/debug/editroom-app --size 1480x940 --stats \
  --import clip1.mp4 --import clip2.mp4 --import tone.wav --append \
  --script /path/to/e2e.txt --capture-dir docs/evidence/p2/e2e/shots
```

- `--script <file>`：逐行执行脚本（见 §2.2）；与 `--capture` / headless `--export`
  互斥；`--capture-dir` 只能与 `--script` 一起用（缺省为脚本同目录下的 `captures/`）。
- `--stats`：退出前向 stderr 打印一行 `Playback::stats()` 计数
  （无打开的播放器时打印 `stats: no player open`）。
- 其余 flag（`--import`/`--append`/`--open`/`--select`/`--save` …）先构建初始工程，
  再进入脚本模式，与普通 CLI 共用 `capture.rs` 的参数解析。`--export-vertical`（原版同名 flag）
  让导出面板以 Vertical 9:16 打开并把裁剪中心设为 (0.3, 0.5)；`--export-reframe X,Y`（扩展）
  指定初始裁剪中心（0..1，越界拒绝）。
- Save As / Open 对话框路径：绝对路径照用；相对路径按工程当前文件所在目录解析（新工程还没有文件时
  按用户主目录：Linux/macOS 用 `$HOME`，Windows 用 `%USERPROFILE%`，没有时回退 `$HOME`），
  **不按进程 cwd**（Finder 启动应用的 cwd 常为 `/`）；主目录也不可用时拒绝并报错；
  两个对话框的提示与四语言文案同步说明该规则。`Editor::open` 本体要求绝对路径（相对路径直接报错，
  不再按 cwd 解析）：应用内打开经 `resolve_open_path` 按上一条规则解析；CLI `--open`、脚本 `open` 与
  `editroom-magic --open` 显式按 **cwd 相对**解析，`--open` / 脚本 `open` 在 stderr 打印解析后的绝对路径
  （`editroom-app: opening <abs>`）。CLI `--save` 与脚本 `save` 仍是 **cwd 相对**，`--save` 在 stderr
  打印解析后的绝对路径。
- 退出码：0 全部步骤成功；1 某步失败/窗口打不开；2 脚本解析错误或参数错误。
  失败时 stderr 打 `editroom-app: script [NN] FAIL: <原因>` 并停在失败步骤。
- `--script` 模式下窗口忽略真实的 OS 鼠标事件（拖动/悬停/点击都只走脚本动词）：真实窗口开在桌面上时，
  指针经过窗口会改掉脚本设好的 skim/选中状态（Wave 4 的 `hover` 断言曾因此偶发失败），脚本会话只由脚本驱动。
- 窗口的原生标题栏（红/黄/绿按钮）在普通运行、`--script`、`--capture` 里都保持可见：壳只画 52pt 标题栏的
  背景、标题/标签与按钮，不画也不隐藏系统按钮（`traffic_light_position` 把它们放进 52pt 栏里）。
  离屏 `shot` / `--capture` 只读 GPUI 内容，所以 PNG 不含原生按钮，标题栏左侧留空属预期；
  `screencapture -l` 的真窗口图里能看到它们。点红按钮关闭窗口、⌘Q / Quit 菜单退出都经过未保存面板
  （Save / Discard / Cancel）：有脏标签时关窗被拒并弹面板，Save 完成后关窗/退出，Discard 直接关，Cancel 留在窗口；
  面板的键盘路径与按钮同一逻辑：Enter = Save、Escape = Cancel、⌘D（Linux/Windows Ctrl+D）= Discard
  （原版 “Don't Save” 的 keyEquivalent；有焦点文本框或路径对话框时不抢占键盘）；
  干净的工程直接关窗/退出（最后一个窗口关闭后进程退出）。退出在拿到窗口/App 的路径上同步执行
  （不依赖下一帧渲染），窗口最小化/隐藏/被遮挡时 ⌘Q 与 Quit 菜单仍走未保存面板并退出。
  外部终止（Dock Quit、注销/关机、别的进程的 `NSRunningApplication.terminate()`、`NSApp terminate:`）也走同一未保存面板
  （issue 26，D-020）：`editroom-platform` 在运行时给 GPUI 的 app delegate 类补 `applicationShouldTerminate:`，
  干净工程 `NSTerminateNow` 直接退出，脏工程 `NSTerminateLater` 并弹同样的 Save / Discard / Cancel 面板，
  Cancel 回 `replyToApplicationShouldTerminate:NO` 留窗，Save/Discard 批准后回 YES 让 AppKit 完成终止；应用自己
  `quit_app` 发起的终止用一次性标志直通，不会二次询问。真窗口证据见 `docs/evidence/p2/appquit14/REPORT.md`；
  该钩子依赖 GPUI 0.3.0 的 delegate 形态（升级需复核），非 macOS 未做对应拦截。

`scripts/e2e-p2.sh` 封装了上述流程（生成 320×180 测试片源 → 构建 evidence 版 →
跑 89 步脚本 → ffprobe/ebur128 校验导出 → 截图数量校验）：

```bash
CARGO_JOBS=4 scripts/e2e-p2.sh
CARGO_JOBS=4 E2E_OUT_DIR=docs/evidence/p2/e2e scripts/e2e-p2.sh  # 指定证据目录
```

缺省输出目录是 `docs/evidence/p2/ui`（保持 P2 UI 报告引用；`E2E_OUT_DIR` 可覆盖）。
日志头部记录时间、cwd、HEAD SHA、运行前 uncommitted 文件数（不含 `.media` 与本次
输出目录）、app/script/shots 路径和会话锁屏状态。截图在脚本开始时清空旧 PNG，
结束时要求 1..=10 张。脚本对导出文件做真实校验：竖向 1080×1920、有音轨、
ebur128 积分响度接近 −14 LUFS、range 导出（in=1 s, out=3 s）时长 ≈2 s 且为 AAC；
WAV 导出为 `pcm_s24le` 48 kHz 2ch 24-bit、in/out 范围 2 s、ebur128 接近 −14 LUFS；
FCPXML 导出为 FCPXML 1.10（event 以输出文件名命名、media-rep 引用源媒体、序列为范围时长、XML 可由 `xml.etree.ElementTree` 解析），
并额外截图 WAV / FCPXML 的导出面板（无裁剪框、各显示自己的摘要）。

### 2.2 指令语法

每行一条指令，`#` 开头为注释；token 用空白分隔，支持双引号分组和 `\` 转义。
`shot` / `compare-shot` 的名字必须是单个安全文件名段（`[A-Za-z0-9_-]`，≤64 字符）。

| 指令 | 语义 |
| --- | --- |
| `key <keystroke>` | 走窗口真实 key handler（如 `key cmd-k`、`key cmd-z`、`key shift-cmd-z`、`key escape`） |
| `command <id>` | 以共享命令表 id 运行一条命令（`run_command_core`，受 `enabled` 门控） |
| `click <x> <y>` | 窗口坐标点击：时间线命中测试 |
| `drag <x1> <y1> <x2> <y2>` | 窗口坐标拖拽：时间线 lanes 拖拽 |
| `click-clip <index>` | 点击 clip 中心（命中测试 + 选中），index 为快照顺序 |
| `drag-edge <index> head\|tail <to>` | 拖 clip 头/尾边缘到时间线 `<to>` 秒（走 TrimDrag；sticky 命令开启时携带相邻 clip） |
| `drag-clip <index> <delta>` | 拖移 clip（ghost/吸附/一次提交） |
| `drag-marker <index> <to>` | 在标尺上把第 `<index>` 个 marker（文档顺序）拖到时间线 `<to>` 秒（真实命中/3px 阈值/吸附/一次 undo）；位移不足 3px 或命中的是别的 marker/播放头时脚本报错 |
| `select <index>` | 按文档索引选中 clip |
| `grade <field> <value>` | 检查器调色滑杆动作（exposure/contrast/saturation/temperature/tint/…） |
| `look <name\|none>` | 检查器内置 Look 选择 |
| `transition-kind <kind>` | 转场类型（`dissolve` / `dipToBlack` / `wipe`） |
| `transition-duration <seconds>` | 转场时长 |
| `caption-style <field> <value>` | 字幕样式字段（`Backend::set_caption_style`，整份样式提交；与 `caption-text` 共用 live 会话，连续修改合并为一步 undo，直到 `end_live_edit`/其它编辑，同 UI 的 `Backend::end_live_edit`）：`size`/`y`/`position`/`x`/`highlight`/`color`/`text_color`/`highlight_color`/`outline`/`outline_color`/`font`/`bold`/`tracking`/`shadow`/`shadow_color`/`shadow_opacity`/`shadow_blur`/`shadow_distance`/`shadow_angle`/`align`/`reveal`；颜色 `#RRGGBB` 或 `#RRGGBBAA`；`x` 写 `none` 清空可选值；`shadow true` 开启（无则建默认阴影），`shadow false` 移除阴影（`None`，同原版 Shadow › Reset），阴影数值字段会自动开启阴影，`shadow_angle none` 只在已有阴影时清角度（不会凭空建阴影）；`caption-style reset` 走 `Backend::reset_caption_style` 即原版 Style › Reset：恢复默认外观但保留 `shadow`/`x`/`y`（整份复位可经 UI 调 `set_caption_style(CaptionStyle::default())`） |
| `caption-hidden <bool>` | 显示/隐藏字幕轨（`Backend::set_captions_hidden`，一步 undo） |
| `caption-text <index\|id> <text>` | 替换一个字幕块文本（按快照 `captions.blocks` 序号或块 `id`；`Backend::set_caption_text`，与 `caption-style` 共用 live 会话、一步 undo；空文本删掉这些词；文本改动会重新排版，断言请以新快照为准） |
| `caption-remove-track` | 删除字幕轨、所有 clip 的 captioned 标记与全部词修正（`Backend::remove_caption_track`，一步 undo） |
| `caption-select <index\|id>` | 选中一个字幕块（按快照 `captions.blocks` 序号或块 `id`；清空片段选择、`captions_focused=false`，同时间线单击字幕块） |
| `caption-toggle <index\|id>` | ⇧ 单击字幕块：把该块加入/移出字幕选择 |
| `caption-focus` | 点击 C1 字幕头（`focusCaptions`）：清空片段与字幕选择、`captions_focused=true`，检查器显示字幕样式面板 |
| `caption-edit <index\|id>` | 双击字幕块：选中该块、播放头移到块中点、聚焦检查器 Caption 文本框（`caption_edit_request` 被检查器取走后为 `null`） |
| `caption-type <text>` | 在已聚焦的 Caption 文本框里输入：把缓冲（`TextInput`，光标移到末尾）替换为 `<text>` 并走 live `set_caption_text`（文本空白时不提交，同原版 `typeCaptionText`；需先 `caption-edit`）。逐键路径走 `key` 动词：←/→/Home/End/↑/↓ 移光标（加 `shift-` 扩展选区），⌘/Ctrl+A/C/X/V 全选/复制/剪切/粘贴（脚本模式无 `App` 时用 shell 内部剪贴板，真实窗口写/读系统剪贴板），`key shift-enter` 插入换行，`key enter` 提交（原版 `.onSubmit`），`key escape` 取消草稿（同 `caption-cancel`）。真实窗口里（非脚本模式）字幕文本框还接受鼠标：按下把光标放到点击处的字符边界，按住拖动选择，⇧ 点击从现有选区锚点（无选区时从原光标）扩展选区，双击选中指针下的词（Unicode 字母数字与 `_` 成词，连续 CJK 为一个词，标点/空白各自成段），三击选中逻辑行，拖到文本框上/下边界外时 33 ms tick 逐行滚动 1–4 行可见窗口并扩展选区；未聚焦时点击同样聚焦并把光标放到点击处（不是末尾；`--script` 仍只走脚本动词，未变）；几何与绘制共用同一折行/可见行窗口模型（issues 43/44）。脚本模式没有真实鼠标，上面的既有步骤不变 |
| `caption-commit` | Caption 文本框 Enter：提交为一 undo 步；空白文本丢弃 live 并清空该块词（`set_caption_text(id, "")`） |
| `caption-cancel` | Caption 文本框 Esc：`discard_live_edit` 回滚 live 输入并还原块原文 |
| `caption-delete` | 删除所选字幕块的词（同时间线 Delete / 命令表 `delete`：逐块清空文本合并为一步 undo） |
| `caption-section <caption\|style\|shadow\|transform> <bool>` | 展开/折叠检查器字幕面板的某一节（Section 头的点击；Caption/Style 默认展开，Shadow/Transform 默认折叠） |
| `caption-menu <index\|id\|blank>` | 在字幕块（或 `blank` 空字幕轨）上打开右键菜单（`lanes_right_down_core`，同真实右键；块未选中时先选它；菜单项 Edit Caption / Delete Caption(s) / Remove Captions from Clip / 分隔线 / Show·Hide Captions / Delete Caption Track） |
| `caption-menu-pick <entry-id>` | 运行打开的字幕右键菜单中某个条目（关闭菜单后走与点击相同的核心；只接受字幕条目） |
| `caption-font-open` / `caption-font-close` | 打开/关闭字幕字体选择器弹层（打开时从窗口的 `all_font_names()` 取系统/已加载字体、聚焦搜索框；原版 `FontPicker`） |
| `caption-font-search <query>` | 在打开的字体选择器搜索框里输入过滤词（不区分大小写，含 System 标签） |
| `caption-font-pick <family\|system>` | 选择字体家族（`system` 或空 = `font_name = None`，未知家族名照写、按钮仍显示）；一步 undo 并关弹层 |
| `caption-color-open <target>` / `caption-color-close` | 打开/关闭字幕颜色行的色板弹层（`target` = `text\|highlight\|outline\|shadow`；Word highlight / Outline 的开关关闭（变暗）时打开会被拒绝，对应真实界面里不可点的色块） |
| `caption-color-pick <target> <index>` | 在已打开的色板里选色块（`actions::CAPTION_PALETTE` 序号，一步 undo 并关弹层） |
| `caption-slider-down <field> <ratio>` / `caption-slider-move <field> <ratio>` / `caption-slider-up <field> <ratio>` | 字幕滑杆拖动三阶段（`field` = `size\|tracking\|shadow_opacity\|shadow_blur\|shadow_distance\|shadow_angle\|x\|y`，`ratio` 0..1）：down 开始 live 样式预览（同时提交打开的字幕文本编辑），move 每步走 live `set_caption_style` 但不记 undo，up 应用最终值并 `end_live_edit` 提交为**一步** undo |
| `prompt <text> [--apply]` | Magic 规划（`--apply` 同时确认应用） |
| `magic-apply` | 确认应用已规划的 Magic 步骤 |
| `seek <seconds>` | 移动播放头（同时结束 skim） |
| `hover <seconds>` | 在时间线该时刻悬停（真实 skim 路径，不含鼠标）：设 skim 时间并在 skim 线上预览，**不移动播放头** |
| `mark <label>` | 打印检查点 `editroom-app: script MARK <label>`（`scripts/onscreen-capture.sh` 等它再抓屏，不用固定 sleep） |
| `search <query>` | 在媒体库搜索框输入查询（走 `SearchIndex`，可断言降级标志；真实 provider 在后台线程，脚本每步后等待其空闲） |
| `export-set <field> <value>` | 导出面板选项：`format`（`video` / `wav` / `fcpxml`；`fcpxml` 只在 `export.fcpxmlEnabled` 开启时可用，否则脚本报错）/`container`/`shape`/`height`/`quality`/`loudness`/`range`/`audio`；裁剪中心 `reframex <0..1>` / `reframey <0..1>` / `reframe X,Y`（改 `shape` 会把中心复位为 0.5,0.5，与原版一致）；`format`/`container` 会同步把导出路径扩展名改成当前格式（`.wav`/`.fcpxml`/视频容器） |
| `reframe-drag <dx> <dy>` | 按预览框像素拖动导出裁剪框（与鼠标相同的按下/移动路径，中心夹在画面内） |
| `panel <settings\|magic\|search\|mcp\|none>` | 打开一个侧面板 |
| `settings-scroll <px>` | 滚动 Settings 面板的键列表 |
| `setting-toggle/-set/-reset/-external <key> [value]` | Settings 面板写路径 / 直接写 JSON（热加载） |
| `export <path> [--overwrite]` | 按当前面板选项做合成导出；目标已存在且无 `--overwrite` 时拒绝 |
| `save <path>` | `Editor::save`（后台线程） |
| `open <path>` | 打开 `.room` 工程（相对路径按进程 cwd 解析，同 `--open`，stderr 打印解析后的绝对路径） |
| `wait <ms>` | 等待（期间仍绘帧） |
| `shot <name>` | 当前窗口离屏抓帧写 `<capture-dir>/<name>.png`；颜色数 <12 判空白失败 |
| `compare-shot <name> <min>` | 当前帧与 `<capture-dir>/<name>.png` 的平均绝对像素差（每 4 个 RGBA 像素取样，取 RGB 三通道均值）须 ≥ min |
| `assert <path=value>` | 断言会话 JSON 快照；值按数字/布尔/`null`/JSON 字面量匹配（否则字符串相等） |
| `assert-exists <path>` | 断言文件存在 |

执行每条非 `assert`/`shot` 指令后会等待后台工作空闲（最多 180 s；assert 20 s、
assert-exists 30 s、shot/compare-shot 20 s）。

### 2.3 `assert` 快照路径

快照由 `crates/editroom-app/src/backend/editor/wave1.rs:1373` `script_state` 生成：

- 根：`project_name`, `saved`, `dirty`, `empty`, `editable`, `duration`, `playhead`,
  `selection_count`, `clip_count`, `marker_count`, `status`
- `clips.<i>.{id,name,kind,start,duration,speed_percent,offline,graded,selected,transition,freeze,reversed,text,gain_db,fade_in,fade_out,ramp,linked}`
- `tracks.<i>.{label,name,kind,muted,solo,hidden,locked,gain_db,duck_under,duck_db}`（`label` 恒为 `V1`/`A1`…；`name` 是轨道名或 `null`；`duck_under` 是被压低的目标轨道 view id 或 `null`）
- `library.<i>.{id,name,offline,path,kind,matches_sequence,used_clips}`（`kind` 为 `video|audio|image`；`used_clips` 为使用该素材的时间线片段组数，链接的视频+音频按 1 计）
- `folders.<i>.{path,name,missing}`（项目链接的媒体文件夹，原版 `Project.folders`）
- `markers.<i>.{time,name,tint}`（`tint` 为 `Marker.Tint` 序号 0..5）
- `grade.{exposure,contrast,saturation,temperature,tint,look,look_intensity,off,graded,shadows}`
- `transition.{kind,duration,direction,softness}` / `text.{string,font_name,bold,size,x,y,outline_on,shadow_on}`
- `eq.{on,preset,bass,mid,treble,cut_rumble}` / `gain_db` / `speed`
- `export.{output,progress,state,message}`（`state` 为 `running|done|failed`）
- `search.{query,hit_count,degraded,reason,transcript_status,transcript_available,tagger_status,tagger_available,searched_tags,searched_transcript,analyzing,analyzed,total,note_count}` / `search_view.hits.<i>.{name,sources,snippet,score}`
- `captions.{present,hidden,count,status,reason,done,total,notes}`：`status` 为 `off|unavailable|listening|ready|no_speech|error`（结构化转写状态；`listening` 带 `done`/`total`，`unavailable`/`error` 带 `reason`）
- `captions.style.{size,y,highlight,text_color,highlight_color,outline,outline_color,font_name,bold,bold_effective,tracking,shadow,align,x,reveal}`（颜色为 `[r,g,b,a]` 0..1；`shadow` 为 `null` 或 `{on,color,opacity,blur,distance,angle}`）
- `captions.blocks.<i>.{id,clip_id,start,end,text,words.<j>.{start,end,text}}`（词表来自 `TranscriptStore` 缓存或后台 whisper 转写；`id` 即 `Backend::set_caption_text` 的块 id）。脚本步骤之后等待后台工作空闲包含字幕转写 worker 与带字幕的合成预览帧；用 `setting-external analysis.whisperBin/whisperModel/cacheDir` 指向假 whisper CLI 与临时缓存即可不依赖真实模型做字幕 E2E。
- `ui.{snapping,skimming,filmstrips,audio_scrubbing,sticky,panel,status,lut_path,lut_error,tab_count,active_tab,tabs}`
- `ui.settings.{path,status,status_raw,stamp,error,values,origin}` / `ui.settings_edit`
- `ui.export.{open,format,extension,container,shape,quality,reframe,output,crops}`（`format` 为生效格式 `video|wav|fcpxml`，`extension` 为当前输出扩展名；裁剪中心 `reframe.[0..1]`、导出尺寸、是否裁剪）
- `ui.theme.{choice,resolved,system,background,panel,text}`（`setting-set`/`setting-external app.theme …` 后下一帧生效）
- `ui.skim_time`（`null` 或秒）
- `ui.{marker_panel,marker_name}`（标记编辑面板是否打开及名称输入框内容）
- `ui.text_focus`（`none|search|dialog_path|export_path|lut_path|magic_prompt|settings_edit|text_string|text_font|text_color|marker_name|track_gain|track_name|caption_text|caption_font_search|caption_color`）
- `ui.{caption_selection,caption_selection_count,captions_focused,caption_edit_request,caption_edit_block,caption_text,caption_text_cursor,caption_text_selection,caption_text_lines,caption_color,caption_color_target}`：字幕选择（块 id 列表 / 数量）、C1 头聚焦、待处理的重打字请求、正在编辑的块、多行文本框缓冲（`caption_text` 字符串、`caption_text_cursor` 字节偏移、`caption_text_selection` 为 `null` 或 `[start,end]` 字节范围、`caption_text_lines` 为按字段宽度折行后的显示行数）；`caption_color_target` 为 `text|highlight|outline|shadow`
- `ui.caption_font_picker.{open,query,fonts,matches}`：字体选择器弹层是否打开、搜索词、系统字体总数、过滤后可选数（含 System）
- `ui.caption_color_picker`（`null` 或 `text|highlight|outline|shadow`）与 `ui.caption_palette`（色板 12 个 `#RRGGBB`）
- `ui.context_menu.{kind,items.<i>.{id,label,enabled,checked}}`：打开的右键菜单（无则 `null`）
- `ui.slider_draft`（`null` 或 `{id,ratio}`）：正在拖动的检查器滑杆草稿（字幕滑杆拖动中为 `caption-size` 等）
- `ui.caption_sections.{caption,style,shadow,transform}`：检查器字幕面板各段是否展开（Caption/Style 默认开，Shadow/Transform 默认折叠）
- `ui.caption_inspector`：检查器当前是否显示字幕面板（字幕轨存在、`captions_focused` 或字幕选择非空，且没有片段被选中）
- `magic.{planned,can_apply,steps,summary,applied,error}`
- `model.{in_point,out_point,revision,dirty,title,width,height,fps,can_undo,can_redo}`
- `player_stats.{frames_decoded,frames_shown,frames_late,audio_underruns}`（无播放器时为 `null`）

## 3. `scripts/e2e-p2.sh` 覆盖表（118 步）

118 步的动词分布：`assert` 48、`shot` 10、`command` 9、`export-set` 8、`seek` 7、`key` 6、
`assert-exists` 5、`select` 4、`export` 4、`drag-edge` 3、`setting-set` 2、`save` 2、`search` 2、
`drag-clip`/`click-clip`/`grade`/`look`/`compare-shot`/`prompt`/`magic-apply`/`open` 各 1。

| 步骤区间 | 操作 | 断言/产出 |
| --- | --- | --- |
| 1–2 | `setting-set app.language en` | 固定英文界面断言（`app.language` 是设置文件键） |
| 3–10 | 初始工程 `save base.room`；`search clip1` 再 `search ""`；`shot 01_initial` | `clip_count=3`；`search.query=clip1`、`search.degraded=true`、`search.hit_count=1` |
| 11–16 | `select 0`；`command snapping`；`drag-edge 0 tail 2.5`；`shot 02_after_trim` | trim 拖尾：`clips.0.duration=2.5`、`clips.0.start=0` |
| 17–18 | `drag-clip 1 0.5`（move 拖拽 + 吸附 + 提交） | `clips.1.start=4.5` |
| 19–26 | `click-clip 1`、`seek 5`、`key cmd-k`（split）、`key cmd-z`（undo）、`key shift-cmd-z`（redo） | split 后 `clip_count=4`；undo 回 3；redo 回 4 |
| 27–34 | `command sticky`；`drag-edge 1 tail 4.8`（sticky trim）；`key cmd-z`；再次 `command sticky` | 相邻 clip 被携带：`clips.1.duration=0.3`、`clips.3.start=4.8`；undo 恢复 0.5/5 |
| 35–43 | `select 0`、`seek 1`、`shot 03_before_grade`；`grade exposure 0.8`；`look "Golden hour"`；`compare-shot 03_before_grade 0.2`；`shot 04_after_grade` | `grade.exposure=0.8`、`grade.look=Golden hour`；预览像素 mean abs diff **2.034**（阈值 0.2） |
| 44–47 | `select 1`、`seek 5`、`command addDissolve` | `clips.3.transition=dissolve` |
| 48–57 | `seek 0`、`command addText`、`drag-edge 4 tail 7.5`、`seek 1.5`、`shot 05_transition_text` | `clip_count=5`、`clips.4.kind=text`、start 0、duration 5 → 拖尾 7.5 |
| 58–67 | `prompt add a marker at 0:02 Intro`；`shot 06_magic_preview`；`magic-apply`；`save final.room` | `magic.planned=true`、`magic.steps=1`；应用后 `marker_count=1`、`markers.0.time=2`、`magic.planned=false`；`assert-exists final.room` |
| 68–72 | `command export` 打开导出面板；`assert ui.export.format=video`、`ui.export.extension=mp4`；`shot 07_export_sheet`；`key escape` | 默认视频格式与 `.mp4` 扩展名；导出面板截图 |
| 73–78 | `export-set shape vertical` / `loudness -14` / `container mp4`；`export out_vertical.mp4` | `export.state=done`、文件存在；ffprobe 校验 1080×1920 h264 + aac 48k stereo，duration 7.5 s（size 见 `e2e.log`）；ebur128 实测 **−14.0 LUFS** |
| 79–85 | `open final.room`；`select 0`；`shot 08_final` | 重开持久化：`clip_count=5`、`grade.exposure=0.8`、`clips.3.transition=dissolve`、`marker_count=1` |
| 86–93 | `seek 1` + `command setIn`；`seek 3` + `command setOut`；`export-set range inout`；`export out_range.mp4` | `export.state=done`；ffprobe 校验 duration **2.000000 s**、1080×1920、aac（range 重编码路径） |
| 94–99 | `export-set format wav`；`assert ui.export.{format,extension}=wav`；`export out_audio.wav` | `export.state=done`、文件存在；ffprobe 校验 `pcm_s24le` / 48000 Hz / 2ch / duration ≈2 s（in/out 范围）；ebur128 接近 −14 LUFS；Python 校验 44 字节头（PCM tag 1、2ch、48 kHz、24-bit、data 长度 = duration×48 kHz×6） |
| 100–107 | `setting-set export.fcpxmlEnabled true`；`export-set format fcpxml`；`export out_timeline.fcpxml` | `ui.settings.values.export.fcpxmlEnabled=true`、`ui.export.{format,extension}=fcpxml`、`export.state=done`；文件含 `<!DOCTYPE fcpxml>`、`<fcpxml version="1.10">`、`<event name="out_timeline">`、`<media-rep kind="original-media" src="file://…clip1.mp4">`，序列时长 `1001/500s`（30 fps 网格上的 2 s in/out 范围），并用 Python `xml.etree.ElementTree` 校验 XML 良构 |
| 108–118 | `command export`；`export-set format wav`；`assert ui.export.crops=false`；`shot 09_export_wav`；`export-set format fcpxml`；`assert ui.export.crops=false`；`shot 10_export_fcpxml`；`key escape` | `ui.export.{open,format,crops}`：WAV/FCPXML 面板 `crops=false`（无裁剪框）；两张面板截图（FCPXML 摘要按 range 裁剪后的计数与时长，WAV 为波形占位 + 估算大小） |

10 张截图（2940×1846 离屏 PNG；本轮证据在 `docs/evidence/p2/export-formats7/shots/`，P2 原始集在 `docs/evidence/p2/e2e/shots/`）：
`01_initial`、`02_after_trim`、`03_before_grade`、`04_after_grade`、
`05_transition_text`、`06_magic_preview`、`07_export_sheet`、`08_final`、
`09_export_wav`、`10_export_fcpxml`。

> 分辨率说明：E2E 导出按工程序列 1920×1080 做缩到 1080×1920 的竖向合成，
> 在 debug 版 app 里逐帧 CPU 合成；range 导出只合成 in/out 范围（2 s，60 帧），
> 不再合成整条 7.5 s 时间线再裁剪（issue 25）；
> 这不是播放/合成性能基准（性能数字见 §4 的 release 基准）。

### 3.1 `scripts/e2e-wave4.sh`（Wave 4 界面 E2E）

```bash
CARGO_JOBS=2 scripts/e2e-wave4.sh
CARGO_JOBS=2 E2E_OUT_DIR=docs/evidence/p2/wave4-ui/e2e scripts/e2e-wave4.sh
```

需要外盘的真实分析资产（模型与测试素材，均不入库；路径可用 `ANALYSIS_MEDIA_DIR` / `CLIP_PYTHON` /
`CLIP_MODEL_DIR` / `WHISPER_BIN` / `WHISPER_MODEL` 覆盖，来源见
`docs/evidence/p2/wave3-analysis/REPORT.md`）。脚本用隔离的 `EDITROOM_SETTINGS_PATH` 与隔离的
`analysis.cacheDir`，在同一个 app 窗口里跑 104 步：

| 区间 | 操作 | 断言/产出 |
| --- | --- | --- |
| `app.theme` | 缺省 `dark`（与原版一致）；`setting-set grey/amber/light`、`setting-external light`（热加载）、`setting-set system`、`setting-reset`；4 张离屏截图 | `ui.theme.{choice,resolved,background,panel,text}`：缺省 `dark` `#0A0A0A`，每档调色板值真的换掉（`#0A0A0A`→`#1C1C1C`→`#100B06`→`#E3E3E0`）；`system` 按系统外观解析；`setting-reset` 回到 `dark` |
| skim | `seek 1`、`hover 3`、`seek 1.5`；截图 | `playhead` 始终不变；`ui.skim_time=3` 后 `null` |
| 导出裁剪中心 | `command export`、`export-set shape vertical`/`height 360`、`reframe-drag -72 0`、`export-set reframe 0.8,0.5`；三张导出 `out_left/out_mid/out_right.mp4`；截图 | `ui.export.{crops,output,reframe}`：360×640；ffprobe 尺寸/时长；首帧平均 RGB：左 (0.3,0.5)=(252,0,0)、中 (0.5,0.5)=(126,0,126)、右 (0.8,0.5)=(0,0,253)（红/蓝左右分色片源），证明裁剪中心真的换窗口 |
| `--export-vertical` | 另起一次 `--open room --export-vertical` 运行 | 导出面板以 vertical 9:16 打开且中心 (0.3,0.5)（同原版 `ExportSheet.swift:366`） |
| 搜索面板 | 先无 provider（降级）；再 `setting-external` 写入 `analysis.whisper*`/`tagger*`/`cacheDir`（stamp 变化重建索引、热加载），真实 CLIP 打标 + whisper 转写；截图 | 降级：`search.degraded=true`、`tagger_available=false`、`transcript_available=false`、文件名命中；热加载后 `analyzing=false`、`analyzed=3`、`note_count=0`、`mountain`→`slideshow`（`tags`）、`quick brown`→`speech_en`（`transcript`） |

13 张离屏 PNG 在 `<E2E_OUT_DIR>/shots/`；日志与脚本原文在 `e2e.log`。

### 3.1.1 `scripts/e2e-i18n.sh`（四语言界面 E2E）

`scripts/e2e-i18n.sh` 用 evidence 构建 + `--script` 对 `en` / `zh-Hans` / `zh-Hant` / `ja` 各跑一次：
先 `setting-set app.language <lang>`（设置文件路径，隔离在
`EDITROOM_SETTINGS_PATH=<target>/e2e-i18n/settings.json`），断言 `ui.i18n.*` 快照里的本地化字符串
（标题栏 pills、菜单/命令标题、检查器、时间线、未保存面板、各面板标题、设置 key 说明、导出选项等），
并依次离屏截图：主界面 / 检查器 / 导出面板 / Settings / Search / Magic / MCP / 未保存面板，存到
`<E2E_OUT_DIR>/shots/<lang>/`（默认 `docs/evidence/p2/i18n/shots`）。另用 `setting-external app.language`
验证外部改设置文件的热加载（en → zh-Hant → ja → zh-Hans）。退出码 0 表示全部断言通过、截图存在、
stdout 干净。结果与截图见 `docs/evidence/p2/i18n/REPORT.md`。

已有的 `e2e-wave3.sh` / `e2e-wave4.sh` / `e2e-p2.sh` 在各自隔离设置文件里固定
`setting-set app.language en`，使它们对英文状态文本的断言不受宿主系统语言影响（本机系统语言为
`zh-Hans-CN`，默认 `app.language=system` 会解析为简体中文）。菜单标题（中/日/繁体）由单元测试
`main.rs` 的 `menus_are_localized_for_every_language` 覆盖。

### 3.2 `scripts/onscreen-capture.sh`（真窗口 `screencapture`）

```bash
scripts/onscreen-capture.sh docs/evidence/p2/wave4-ui/onscreen
ONSCREEN_SHOTS=core scripts/onscreen-capture.sh <dir>   # 只拍 01..05 + 02b（issue 12 复跑）
# 界面语言：ONSCREEN_LANG 默认 en，可设 en | zh-Hans | zh-Hant | ja；
# 四语真窗口截图见 docs/evidence/p2/i18n/onscreen/<lang>/（每语 6 张核心镜头）。
ONSCREEN_LANG=ja ONSCREEN_SHOTS=core scripts/onscreen-capture.sh docs/evidence/p2/i18n/onscreen/ja
```

解锁会话里对真实窗口 `screencapture -l <windowid>` 抓图。每次启动都用 `EDITROOM_SETTINGS_PATH`
指到 `<out-dir>` 下的独立设置文件（不读、不写用户的真实设置），并在其中写入 `app.language`
（`onscreen-settings.json`、`theme-*-settings.json`、`analysis-settings.json`；默认 `ONSCREEN_LANG=en`，
可设 `en|zh-Hans|zh-Hant|ja`，非法值退出码 2），使上屏证据界面语言可复现，不受宿主系统语言影响
（`app.language` 是设置文件键，不是环境变量；见 `docs/I18N.md`）。`ONSCREEN_SHOTS=core` 拍
`01_editor_paused`、`02_playing`、`02b_playing_later`、`03_export_panel`、`04_magic_panel`、
`05_graded` 六张；四语真窗口截图在 `docs/evidence/p2/i18n/onscreen/<lang>/`。`ONSCREEN_SHOTS=full`
（任意非 `core` 值等价）跑全量 14 镜头；四语全量图在 `docs/evidence/p2/i18n/onscreen-full/<lang>/`
（2026-12-20，解锁会话，每语 14 张 2940×1846，见 `docs/evidence/p2/i18n/REPORT.md` §8.4）。
**状态同步（issue 12 守卫）**：
每个脚本化镜头先在 `--script` 里断言期望状态（`playhead`、面板、导出面板、裁剪中心、主题、搜索命中等），
最后 `mark <label>`；shell 等 app 日志出现 `script MARK <label>`（不是固定 sleep）再抓屏，并且连续两次
（间隔 0.4 s）抓图的 PNG 必须**逐字节相同**才算稳定，否则重抓（最多 6 次）；app 提前退出或任一步
断言失败都判该镜头失败。镜头：`01_editor_paused`、`02_playing`/`02b_playing_later`、
`03_export_panel`、`04_magic_panel`、`05_graded`、`06_export_crop`（vertical 9:16、中心 0.3,0.5）、
`07..11_theme_{system,dark,grey,amber,light}`、`12_search_tags`（真实 CLIP 打标 `mountain`）、
`13_search_transcript`（真实 whisper 转写 `quick brown`）。`06..13` 需要外盘真实分析资产（见 §3.1），
`ONSCREEN_SHOTS=core` 时跳过。

### 3.2.1 `scripts/linux-i18n-capture.sh`（Linux CJK 字体四语真窗口抓图）

Linux 上 gpui 0.3.0 没有 `Window::render_to_image`，四语界面用 colima 容器里 Xvfb 下的真实 X11 窗口验证：

```bash
COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-i18n-capture.sh
COLIMA_HOME=/Volumes/DataExt/tmp/colima scripts/linux-i18n-capture.sh docs/evidence/p2/i18n/linux
COLIMA_HOME=/Volumes/DataExt/tmp/colima SKIP_SYNC=1 SKIP_BUILD=1 scripts/linux-i18n-capture.sh
```

前提：`scripts/linux-colima.sh` 建好的 colima VM（4C/6G，profile 在 `/Volumes/DataExt/tmp/colima`）与
`editroom-linux` 容器（停止的会 `docker start`）。脚本默认把 worktree rsync 到
`<LINUX_DIR>/vm/src`（`LINUX_DIR` 默认 `/Volumes/DataExt/tmp/editroom-linux`），在容器里
`cargo build -p editroom-app --features evidence -j $CARGO_JOBS`（默认 2；`SKIP_SYNC=1`/`SKIP_BUILD=1`
复用已同步源码/已构建二进制）；缺 `imagemagick`/`x11-utils` 或 `fonts-noto-cjk` 时只在容器内
`apt-get` 安装（不动宿主）。随后对 `en` / `zh-Hans` / `zh-Hant` / `ja` 四语各用**独立隔离的**
`EDITROOM_SETTINGS_PATH`（`{"app.language": "<lang>"}`，不读写用户真实设置）启动真实
`editroom-app --new`，用 `scripts/lib/x11-capture.sh` 的 `x11_wait_window_id("editroom-rs")`
等窗口、`x11_grab_window <id>`（ImageMagick `import -window`）抓真窗口，`x11_ymax >= 32`
（ffmpeg signalstats）判非空白。输出到 `OUT_DIR`（默认 `docs/evidence/p2/i18n/linux`）：
`shot-<lang>.png` 4 张、每语 `app-<lang>.log` 与 `linux-i18n-capture.log`（宿主/容器/字体的
`fc-list :lang=zh`/`:lang=ja` 与 Noto CJK 家族、xwininfo、app 日志、YMAX/YAVG/md5/verdict、
汇总）。退出码 0 仅当四语窗口都出现且抓图均非空白。

## 4. 播放质量指标（PlayerStats）

### 4.1 运行方式

```bash
CARGO_JOBS=4 scripts/playback-metrics.sh
CARGO_JOBS=4 PLAYBACK_SECONDS=10 scripts/playback-metrics.sh
PLAYBACK_OUT_DIR=docs/evidence/p2/e2e scripts/playback-metrics.sh
```

脚本会：缺失时调用 `scripts/gen-demo-media.sh` 生成 `.media` 测试素材 → 构建
`cargo build -p editroom-media --release --example player_bench` → 跑 4 组
（`{1080p_3clip, 720p_3clip} × {software, videotoolbox}`，每组 `--seconds 10`）→
覆盖写 `playback.log`（环境/时间线/原始 stderr 与 RESULT_JSON/汇总表）和
`playback.json`（JSON 数组，RESULT_JSON 加上 `run/load/timeline/seconds_requested`）。
任一 run 非 0 或未输出 JSON 时脚本非 0；`videotoolbox` 若回退会如实记录在
`backend_actual` / `fallback_reason`（本机实测无常回退）。

底层单次命令：

```bash
cargo run -p editroom-media --release -j 4 --example player_bench -- \
  .media/demo/dillama-arrival.mp4 \
  --timeline .media/demo/dillama-arrival.mp4,.media/demo/dillama-fence.mp4,.media/demo/dillama-jump.mp4 \
  --backend software --seconds 10
```

### 4.2 时间线与负载

| 负载 | 3 段素材（总长 32 s） | 分辨率/编码/帧率 |
| --- | --- | --- |
| `1080p_3clip` | `demo/dillama-arrival.mp4` 12 s + `dillama-fence.mp4` 10 s + `dillama-jump.mp4` 10 s | 1920×1080 H.264 (all) @24 fps |
| `720p_3clip` | `clip-a.mp4` 12 s + `clip-c.mov` 8 s + `clip-a.mp4` 12 s | 1280×720：clip-a H.264@30 / clip-c HEVC@25 / clip-a H.264@30（ffprobe 见 `playback.log`） |

每次只播前 10 s（`PLAYBACK_SECONDS`），不跑完 32 s，避免单次测量过长。

### 4.3 口径（重要）

- **PlayerStats 窗口**：所有计数自 `Player::open` 起单调累加，包含 `play()` 之前的
  解码 lead-in 以及整个 `--seconds` 播放窗口；不是只统计播放窗口内的增量。
  `shown_fps_avg = frames_shown / wall`（wall 为播放窗口秒数）；
  `per_second_shown` 是播放窗口内每秒增量；`cpu_percent` 是播放窗口内进程级
  `getrusage`（user+sys）差值除以 wall，**不是单线程**。
- **frames_decoded / frames_shown / frames_late**：`frames_decoded` 为任何后端解码的
  视频帧数；`frames_shown` 为按时槽发布（publish）的帧数；每发布一帧记录
  `lateness = max(0, now − 该帧排定时刻)`；`frames_late` 为解码/发布晚于其时间槽
  （超过 1 个帧间隔）的帧数（可能被跳过或迟到显示）。
- **lateness p50/p95/max**：对已发布帧的 lateness 样本取分位；样本环形缓冲最多
  4096 条（`engine.rs` `LATENESS_SAMPLES`），本测量每组 240–301 个样本，
  `lateness_samples` 与 `frames_shown` 一致。这是**音画证据**：帧相对排定显示的迟到，
  不是音频设备输出延迟。
- **audio_underruns**：cpal 回调在 ring 缓冲区取不到音频数据（mix underrun）的次数；
  `player_bench` 固定 `silent: true`：音频设备与管线是真实的（打开设备、渲染线程、
  ring、回调都在跑并计数 underrun），但送给设备的采样是全零，主时钟用系统墙钟而非
  输出设备时钟（见 `player.rs` `PlayerOptions::silent` 文档）。因此：
  - 能回答「音频管线是否断粮、视频帧是否按时槽发布、解码/轮询 CPU 开销」；
  - **不能**回答真实可听输出下的音画同步、设备时钟漂移或蓝牙延迟
    （本机真机上屏/可听同步测量未做，见 §6 未验证项）。
- **线程口径**：`Player::open` 起 2 个 worker 线程（`editroom-audio-render`、
  `editroom-video`）+ CoreAudio 输出回调线程 + benchmark 主线程（60 Hz 轮询
  `frame()`/`position()`/`stats()`）。
- **机器/会话**：`playback.log` 头部记录机器型号/系统/CPU/内存、rustc/cargo、
  HEAD、uncommitted 数、会话锁屏状态（`ioreg -n Root -d1 -a | plutil -extract
  IOConsoleUsers` 的 `CGSSessionScreenIsLocked`）。锁屏不影响 silent 基准
  （不用 display link，也不抓屏），但非 silent/真上屏测量需解锁后复测。

### 4.4 本次结果摘要（原值见 `docs/evidence/p2/e2e/playback.log` / `.json`）

机器：Mac16,12 · macOS 27.2.1 · Apple M4 · 10 逻辑核 · 16 GB RAM；
rustc/cargo 1.100.0；会话在测量时为 unlocked；每组 10 s。

| run | backend_actual | frames_decoded | frames_shown | shown_fps_avg | frames_late | audio_underruns | late p50 / p95 / max (ms) | cpu% (process) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| 1080p_3clip / software | software | 246 | 240 | 24.00 | 1 | 1 | 0.66 / 2.42 / 49.72 | 34.4 |
| 1080p_3clip / videotoolbox | videotoolbox | 246 | 240 | 24.00 | 3 | 1 | 5.19 / 9.15 / 137.99 | 14.4 |
| 720p_3clip / software | software | 308 | 301 | 30.09 | 0 | 0 | 0.47 / 1.18 / 12.93 | 13.7 |
| 720p_3clip / videotoolbox | videotoolbox | 308 | 301 | 30.09 | 2 | 0 | 0.74 / 1.19 / 87.68 | 9.7 |

观察：两只后端都正常启用（`fallback_reason=null`）；VideoToolbox 进程 CPU 明显低于
software，但 lateness 分位更高（解码/送帧在异步回调里，迟到样本抬高 max）。1080p
两组各有 1 次 audio underrun（启动阶段；stderr 有 `audio stream error: A buffer
underrun or overrun occurred.`），720p 两组为 0。每组的 `frames_decoded` 比
`frames_shown` 多 6–7 帧（lead-in/预解码），`shown_fps_avg` 与片源帧率一致（24 /
30）。这些数字来自本机一次运行，不是统计均值；复跑命令见 §4.1。

## 5. 锁屏 / 真上屏

- 本会话开始检查时（16:44 +0800）`CGSSessionScreenIsLocked: true`（锁屏）；
  16:53 再查时该键消失（已解锁），`screencapture -x` 返回 0。
- 真上屏窗口图：`CARGO_JOBS=4 scripts/capture-window.sh
  docs/evidence/p2/e2e/editroom-app-screencapture.png` exit 0
  （`CAPTURE OK: window 64564`，2940×1846 PNG 420912 B，已入库）。
  它抓的是 editroom-app 的 `--demo` 对齐壳窗口（该脚本固定启动 `--demo`），
  不是 e2e 的真实 editor 工作区；`screencapture -x` 的整屏图（2940×1912）只用于
  确认可用性，未入库并已删除。
- 10 张 E2E 截图仍是 `Window::render_to_image` 的**离屏**渲染，不是屏幕抓图。
  锁屏时不会跑 display link，这些离屏路径不受锁屏影响。

## 6. 其它脚本与门禁

常用回归命令与本次退出码记录在 `docs/evidence/p2/e2e/REPORT.md`：
`scripts/smoke.sh`、`scripts/mcp-smoke.sh`（`MCP_SMOKE_LOG` 指定临时日志避免覆盖
已入库 mcp 证据）、`scripts/p1-evidence.sh`（跑后 `git checkout -- docs/evidence/p1`
还原）、`scripts/ui-align.sh`（跑后还原 `docs/evidence/ui-alignment`）、
`scripts/magic-evidence.sh`（跑后还原 `docs/evidence/p2/magic`）、以及干净树上的
`CARGO_JOBS=4 LOG_DIR=docs/evidence/p2/e2e/gates scripts/gates.sh`。

## 7. 未验证项

1. **可听输出 / 设备时钟下的音画同步**：`player_bench` 固定 `silent: true`
   （设备时钟被系统墙钟替代，输出全零）；真实扬声器/耳机输出、蓝牙高延迟设备下的
   audio_underruns 与 lateness 未测。`screencapture` 可用的解锁环境只补了窗口截图，
   未做「真上屏 + 可听」的播放同步测量。
2. **真实上屏的呈现帧率/present 延迟**：player_bench 是 60 Hz 轮询离屏 `frame()`，
   不含 GPUI display link、`nextDrawable` 等待和屏幕 present；不能外推为上屏结论。
3. **真实 editor 工作区的窗口截图**：`capture-window.sh` 只抓 `--demo` 对齐壳；
   真实 editor（带工程打开）的屏幕抓图未做。
4. **1080p 合成的实时性**：e2e 的合成导出在 debug 构建下逐帧 CPU 合成，仅验证正确性
   （尺寸/时长/响度/像素差），不是性能数字；release 合成帧耗时见
   `docs/evidence/p2/render/REPORT.md`。
5. **Linux/Windows**：E2E 与播放指标仅在 macOS（Metal/VideoToolbox）验证。
6. **VideoToolbox 与 software 的样本噪声**：每组仅 1 次 10 s 运行，未做重复运行统计；
   `audio_underruns=1`（1080p）发生于启动阶段，未做多次复现区分。
