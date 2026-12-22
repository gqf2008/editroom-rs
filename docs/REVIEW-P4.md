# Wave 4 独立评审记录（遗留项收尾）

> 与 `docs/REVIEW-P3.md` 同一纪律：作者不自评，独立评审代理只读评审，结论 `ACCEPT` / `ACCEPT WITH CHANGES` / `REJECT`，
> P0/P1 修复或给出书面处置，修复后由原评审者复核 delta。评审工作稿在 `/Volumes/DataExt/tmp/review-wave4-*.md`。
> 计划：`docs/LEFTOVERS-PLAN.md`（`6b4c2c2`）。

## 总览

| 路 | 分支 | 评审结论 | 修复后复核 | 合并提交 |
| --- | --- | --- | --- | --- |
| D 下载加固 + 工具/文档 | `team/tools-parity4` | ACCEPT WITH CHANGES（无 P0/P1，P2×4） | ACCEPT | `76698eb` |
| A 分析 | `team/analysis-parity4` | ACCEPT WITH CHANGES（P1×2 + P2） | ACCEPT | `67b585f` |
| U 界面 | `team/ui-parity4` | ACCEPT WITH CHANGES（P1×1 + P2×7） | ACCEPT WITH CHANGES（仅 2 条文档行，已在 main 上更正） | `ad70e4f` |
| X 导出 | `team/export-parity4` | ACCEPT WITH CHANGES（P1×3 + P2×6） | ACCEPT | `2309f9a` |
| P 平台 | `team/platform-parity4` | ACCEPT WITH CHANGES（P1×1 + P2×8） | ACCEPT | `00f1692` |
| R 渲染 | `team/render-parity4` | ACCEPT WITH CHANGES（P1×2 + P2×9） | ACCEPT | `5dbb600` |

## D — 下载加固、测试工具、播放器 issue 6、上屏文档回填（合并 `76698eb`，分支 HEAD `c703645`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0/P1）。

已核对通过：`download_media` 用 ureq `Resolver` 把校验过的地址固定到 TCP 对端（每跳新建 agent，SNI/Host 仍是主机名，非 URL 主机 fail-closed，`http://localhost` 要求全部解析为 loopback）；`Sources.txt` 改为在句柄上检查（Unix `O_NOFOLLOW`+`O_NONBLOCK`+fstat；Windows `FILE_FLAG_OPEN_REPARSE_POINT`，未实机验证）；`test-flake-hunt.sh` 看门狗真的结束挂死子进程、`--runs 08` 按十进制 8；16 个脚本 `cd` 先于 source；帧池修复与 scaler 重建测试经代码核对与实跑成立；`check-spike-tables.py` 逐格对照日志 rc 0；mcp-smoke 341 checks；无新依赖、无 env 行为开关。

- **P2-1（已修复）**：seek 跳过帧与 `rebuild()` 的缓冲永远回不了池（`next_frame_into` 总把帧存进 `shown`，`try_unwrap` 失败）。修复：`forget_shown()` + `rebuild()` 先丢解码器再 `flush_queue()`；新测试 `seeking_past_a_long_gop_recycles_the_skipped_frames` 修前 109 次 ≥1 MiB 分配 → 修后 4 次（阈值 ≤8）。
- **P2-2（已修复）**：分配测试缺 `CARGO_TARGET_DIR` 时静默跳过 → 打印 `skipping:`；帧数下限按窗口经过时间折算（30 fps 的 60%）。
- **P2-3（已修复）**：`docs/ARCHITECTURE.md` §5「同一天」改为明确日期（锁屏轮 2026-12-18、解锁会话 2026-12-19）。
- **P2-4（已修复）**：`test-flake-hunt.sh` 缺值参数走 usage（rc 2）；`--timeout` 上限 604800 s，不再算术溢出。
- **残留备注（非阻塞）**：`pool.rs:238-240` 注释与 REPORT 两处「≥25 帧」措辞待随下次改动更新；两个分配计数测试共享 crate 级计数且在并行下窗口不重叠（作者 100 轮 × 评审 10+ 次 0 失败），若偶发可加测试互斥锁；「修后 4 次」无原始日志行（断言只打印失败时数字）。
- **未验证**：Windows 分支未实机编译运行；真实公网 HTTPS/TLS 未测（仅回环明文）；DNS 解析无超时（既有）。

## A — 分析（评审 ACCEPT WITH CHANGES，修复中）

P1-1：流式抽音频在每个落在解码帧中间的 60 s 窗口边界重复（或截断）最多 64 ms（实测 AAC 32 ms）；根因在 `editroom-media/src/audio.rs` 的 `next_chunk` 钳位与 `keep_within` 偏移。P1-2：`analysis-clip-tagger-server.py` 漏传属性阈值（颜色/光照用 0.20 而非 0.40），证据与报告命中数不符。另有报告数字/措辞与日志不一致的 P2 若干。已授权作者修改 `editroom-media/src/audio.rs` 并重跑受影响的基准。

## A — 分析收尾（合并 `67b585f`，分支 HEAD `397fe73`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**。

已核对通过：流式 WAV 与整段解码同长（`long_30m.mp4` 28 800 000 帧 diff 0，逐窗口 lag 全 0；`in125.m4a` 窗口 0/1/2 lag 全 0）；抽音频 60 min 峰值 RSS 32.7 MiB（旧 355.1 MiB）、0.6 s 预算能停；2 h/30 min 端到端日志入库（RTF、RSS、段数）；CT2 `--model_directory` 修正且实跑；CLIP 阈值 0.20/0.40、HTTP 与 CLI 标签集相同；报告数字与日志逐项一致（POST 7+GET 1、负载口径、22 个标签、abstract P 0.615）；media+analysis 175 passed；泄漏与凭证检查通过。

- **P1-1（已修复）**：`AudioStream::next_chunk` 增加 `has_pts`/`preroll_pending`（seek 后首个带真实 pts 的块保留真实起点，其余与 flush 块钳到 cursor）；`keep_within`/`Buckets::push_chunk` 用有符号 offset 丢弃 from 之前的样本；`decode_audio` 预留容量修掉 realloc/RSS 回归。新增 media 125 s AAC 跨帧边界测试（lag ≤1、总量差 ≤1 解码帧）、`ClipAudioReader` pre-roll 裁剪测试、analysis 5 s AAC 2 s 窗口测试。REPORT/README 的「每窗口 ≤1 帧×60」错误解释已改。
- **P1-2（已修复）**：`analysis-clip-tagger-server.py` 显式传 `attribute_threshold`（默认 0.40），health 报阈值与 14 个属性标签，`--host ::1` 用 AF_INET6；`tagger-url-check.sh` 断言 confidence ≥ 分组阈值且 HTTP 与 CLI 标签集一致、`check_rc` 先捕获；证据已重跑（`blue` 只命中 `night.jpg 0.81`，`dark` 0 命中）。
- **P2（已修复）**：POST 计数 7+1、噪声片段 WER 矛盾句、负载口径与每批 load 落盘、22 标签、abstract P 0.615、30 min 日志入库、`clip-eval` 命令重定向、README 去 `medium/`、ground-truth 版本 `wave4.2`、3.8/7.7 MB 注释、`90 provider + 24 direct`；`analysis-model-bench.sh` 的 CT2 标签加 `ct2-` 前缀并重跑；超时预算测试改为更稳的 0.25 s/2 s（高负载 100 轮 0 失败）。
- **残留 P3（不阻塞）**：每 60 s 窗口 seek 后 AAC 首帧（≤1024 样本）有解码器重启衰减，已在 REPORT/README 写明；AAC 新测试无 ffmpeg 时静默跳过；`model-bench.txt` 一处快照旧前缀；`decode_audio` 预留容量对损坏容器无硬上限；`docs/SETTINGS.md` 建议文本已由 Leader 在合并时落。
- **未验证**：medium 模型、openai-whisper flavor、CLIP 物体类/准确率（仅 30 图小集）、`::1` 实际绑定（仅代码审阅）、真实外网/WAL 端到端。

## U — 界面（合并 `ad70e4f`，分支 HEAD `6703106`）

评审结论：**ACCEPT WITH CHANGES → 修复后仅余 2 条文档行（已在 main 上更正）**。

已核对通过：四套调色板 33×4 字段与原版 `Theme.swift` 逐值相等；导出裁剪预览几何与 `cover_canvas` 窗口比例一致、E2E 像素证据属实；搜索后台线程不阻塞 UI、旧结果不覆盖新结果、`taggerUrl` 仍只允许回环；skimmer 符合原版主干且 `--script` 只影响脚本会话；`onscreen-capture.sh` 窗口选择/双抓稳定/隔离设置正确；issue 8 四项与代码吻合；无新键、无 env 行为开关。

- **P1-1（已修复）**：`app.theme` 键表缺省 `system` → 本机默认浅色，与原版 `?? .dark` 相反。改为缺省 `"dark"`（`editroom-settings` keys + 测试、`Choice` 回退 `Dark`、SETTINGS/E2E 断言同步），默认镜头重拍为深色。
- **P2-1..7（已修复）**：搜索进度 Index 前显示 0/N；重建只看库签名或 `AnalysisConfig` 摘要（无关设置不重启分析）；`shutdown()` 清 `search_job`（在途子进程不可立即取消 → issue 15）；Space 从 skimmer 起播 + `duration>0` + 帧对齐 + UI 层 Probe 单测（hover 只 `set_skim` 不 `seek`）；REPORT 的 `stable=yes` 口径改为静态 12/14、复跑 32/48（播放镜头 `shot_once`）；`crops` 容差 0.001 与 `cover_canvas` 对齐；复跑证据去重 48→27 张（44→32 MB）；P3（`Choice::parse` 拼写、trap 清进程、`cd || exit`）。
- **评审修复轮发现的既有 flake（已修）**：`closed_loopback_addr()` 只靠 `bind(127.0.0.1:port)` 验证候选，macOS ControlCenter（AirPlay Receiver）通配监听 `*:7000` 时该 bind 仍成功而端口可达（`reachable in 0 ms`）。修法：临时 listener 释放后再 `connect_timeout(50ms)` 必须失败；新单测。注意：门禁里最早那次失败是端口 `57811`，该次触发源仍未解释（不归因到这个修复）。
- **文档更正（Leader 在 main 上）**：REPORT 测试数 94→95（77→+18）；旧套件回归日志按 main 重跑结果更新（见下）。
- **未验证/限制**：系统外观运行中切换未测；`taggerUrl` 未在 app 内实跑；裁剪中心仅 16:9→9:16 红蓝分片像素证据；真窗口复跑期间机器有其它负载；见 issue 15/16。

## R — 渲染（合并 `5dbb600`，分支 HEAD `66d7b01`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0）。

已核对通过：Apple Log 数学与原版 `SourceColor.swift` 逐项一致（评审 Python 独立复算曲线/矩阵/Log camera/knee 12 位小数吻合）；CoreText 对照日志与 Rust 输出逐 script 一致（Devanagari/Gujarati/Gurmukhi/Tamil/Khmer/Myanmar）；基准 4 夹具×3 case 与日志一致（H.264 720p 8.5×、1080p 7.4×、360p 13.1×、HEVC 17.3×，memory/spill 像素全一致）；预览 provider 同 revision 复用、不写 spill；HDR 结论克制；范围/无新依赖/env/署名核对通过。

- **P1-1（已修复）**：HEVC alpha 不能看首帧像素值（首帧全不透明、后续透明的流会丢 alpha，相对 main 是回归）。改为按解码器输出像素格式判定（`alpha::decoder_output_pix_fmt` 解析 `yuva420p`/`yuv420p`），有 alpha 平面一律走 alpha pipe；新回归测试「首帧 255、后续 128」。
- **P1-2（已修复）**：spill 候选写卷根/盘根且 Linux 纳入了内盘分区。改为只写 `<mount>/tmp`（缺失时创建）；Linux `/proc/mounts` 仅 `/media`、`/run/media`、`/mnt` 下块设备与 virtiofs/9p/NFS/SMB 共享挂载，排除内盘分区与系统目录；Windows 仅 `X:\tmp`。
- **P2（已修复）**：探测结果按（路径,size,mtime）有界缓存；候选按序可写性探测顺延；baked cube 缓存上限 40（对齐原版）；`keeps_log` 实现（Log 源 + `look_is_log` 非内置 `.cube` look 时跳过源转换并保留 exposure/temperature）；shaping 测试可移植（CoreText 金值仅 macOS、字体缺失 skip）；去掉 1 s reorder guard 与「decode order」错误口径；Kannada/Apple Log 措辞按日志更正；预览倒放行为测试（同 revision build 1 次、换 revision 重建、超预算 note 回退）；REPORT 写明 128 MiB 为每层预算。
- **残留（非阻塞，记 issue 18）**：cube 缓存测试并行窄竞态；探测缓存也缓存瞬时 `Err`；解析 ffmpeg 默认 stderr 文本。**转交 issue 17**：默认 open-GOP HEVC 下 `editroom-media::VideoDecoder` seek 返回 CRA 帧（缓冲路径正确）。
- **未验证**：Linux/Windows spill 与复杂字体仅纯逻辑/可移植测试；Apple Log 自动检测仍不支持；HDR 工程输出未实现；Apple Log 端到端受 10-bit→8-bit BGRA 解码限制（max diff 11.76/255，数学 1e-5）。

## P — 平台（合并 `00f1692`，分支 HEAD `1982325`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0）。

已核对通过：macOS smoke 路径逐字未变；`x11-capture.sh` 只写 stderr、stdout 干净；E2E 步骤号与驱动 `ok:` 行 1:1；`e2e-wave3.sh` 分支里未放宽断言；卷属性探测仅在大小写折叠卷跳过、ext4 上仍断言；`locate_ffmpeg` 原有候选顺序不变；`home_dir()` 语义与调用方；Windows FFI/taskkill 的 cfg 正确；证据与报告数字一致（run4 1034 passed、tar 大小、e2e-p2 1.780/1660346 B、cage YMAX=235、weston panic）；无凭据/大文件/新依赖/行为开关。

- **P1-1（已修复）**：Linux E2E 不因空白/跳过截图失败。新增 `x11_e2e_check_shots`（任一行非 `nonblank` 或 `nonblank` 数 ≠ plan 行数即失败；watcher 越过记 `missed`），`e2e-p2.sh`/`e2e-wave3.sh` 折进 `fail`；5 夹具自测 + 重跑 e2e-p2 通过。
- **P2（已修复）**：Linux smoke 只抓新出现的 `editroom-rs` 窗口 id（不再抓根窗口）；`x11_mean_abs_diff` 尺寸不同 255.000/`|| true`/alpha 说明；打包 GPL 守卫 fail-closed（空 `configuration:` 拒绝，PS `$null.ToString()` 修）；缺 ffprobe 告警、verify probe 用同目录/AppDir；`split_search_path` 仅绝对项（含 Windows 拼写）；`taskkill` 走 `%SystemRoot%\System32`；合并 main 保留「先 cd 再 source」；run4 最终 HEAD 8 门禁全 0。
- **残留（已记 issue 19/20 并修文档）**：`editroom-media` scaler 测试依赖 ffmpeg ≥7 `-colorspace` 行为；`tagger_provider` 假 CLI 脚本 virtiofs 上偶发 `Text file busy`；E2E 仍抓根窗口（Xvfb 下无问题）；AppImage 未产出；Wayland 仅 headless cage；Windows 实机未验证。

## X — 导出（合并 `2309f9a`，分支 HEAD `aca299d`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0）。

已核对通过：音频 DSP 层（`StreamMixer`/`LoudnessMeter`/`AlignedLimiter`/`normalize_plan_with`）与旧实现逐位测试（1/977/2400/2401/48000 分块、duck 前瞻、limiter 短缓冲）；EQ 两处修复正确；HEVC 仅 `hevc_videotoolbox`（无 x265 链接/参数）、`hvc1`、WebM 拒绝；quality 映射与原版 `Exporter.swift` 的 bpp/HEVC×0.62/关键帧/AAC 码率一致；MCP 音频后台作业与视频 job 同构；无凭据/大产物入库；9+7 提交带署名。

- **P1-1（已修复）**：44.1k 等非整除率 PCM 源窗口边界亚采样相位跳变（每 10 s 一次台阶；测试 clip 全 ≤10 s 没跨窗）。`decode_window` 窗口起点对齐源采样网格（`step = 48000/gcd(48000,R)`，44.1k→160）；回归测试 12.5 s 44.1k 非对齐起点跨窗逐位一致。
- **P1-2（已修复）**：`render_audio` 被改成流式后「新旧逐位一致」没有真正测到旧实现。测试内保留 `legacy_render_audio`（取自 `6b4c2c2`）并与新流式端到端逐位对比（44.1k 非对齐、8k、speed 16、AAC、voice-isolation、响度/limiter、不可测、静音、空工程）；文档改正（EQ 修复改变相对旧 audio crate 结果的说明）。
- **P1-3（已修复）**：MCP `format:"audio"` 无 `range_only` 时静默按工程 in/out 裁剪。改为 `options.range.or(Some((0.0, project.duration())))` 与视频一致；composed 与 MCP 各补回归测试。
- **P2（已修复）**：speed>10 跨窗填满 + `pcm_scratch` 有界（speed 16 逐位）；`SpillFile` 先关后删；HEVC+WebM 与 encoder/codec 不一致拒绝；编码参数集中到 `editroom-export/src/options.rs`（planner 与 render 共用）；REPORT 数字与日志对齐（负载、删无日志数字、补 fmt/clippy 日志、冒烟 345）；小项（临时名计数器、`Strategy` 注释、`render_audio_wav` 契约等）；复核补充：`decode_window` 在 `0 < w_from ≤ 2400` 的 usize 下溢一行修复 + 单测。
- **残留（记 issue 21）**：压缩源/voice-isolation 整段解码；app 导出面板路径仍用 `render_audio`（Vec 收集 + 系统 temp 溢出）；SIGKILL 溢出文件残留；HDR 未实现；1 h 实测用 8 kHz 源（44.1k 由单测覆盖）。
- **接口变更**：`editroom-render` 不再公开 `select_encoder`（工作区内无调用方，快照已更新）；新增 `RateControl`/`export_composed_with`。

## 追加：内置扬声器音画同步补测（2026-12-20）

评审结论：**ACCEPT WITH CHANGES → 修复后**（无 P0；1 条 P1 + 7 条 P2，均只涉文档/复现脚本）。

- 测量：Owner 批准临时把默认输出切到内置「MacBook Air扬声器」，Spike B `live` 60 s：device 60 + safety 48 帧 + 256 缓冲 = 7.583 ms；
  1800 帧（该轮刷新回调 30 Hz、interval 33.32 ms）、11847 次回调、mean +3.88 ms、|e| p95 4.06 / max 4.11 ms、drift +0.016 ms；测后全部还原并与测前状态逐项一致。
- **P1-1（已修）**：初稿把延迟分解写成 buffer 256 + device 108 + safety 0，与原始日志「device 60 + safety 48」不符（总和 364 帧不变）；已按日志更正三处文档。
- **P2（已修）**：补 `power-state-after.txt` 并标注 AC/`lowpowermode` 是测后查看而非 `session.log` 记录；复现脚本用 `PRE_MUTED` 还原静音、`trap -` 移到 `restore()` 末尾；注明 caffeinate kill 由评审 `pgrep` 确认无残留；ARCHITECTURE U2/FULL-PARITY §9 措辞对齐。**P2-5**（新表纳入 `check-spike-tables.py`）记 issue 23，未做。
- 证据：`docs/evidence/p2/wave4-avsync-builtin/`；未验证：耳听、绝对物理校准（issue 3）、显示管线固有延迟、30 Hz 刷新原因（issue 22）。

## 追加：窗口控制按钮修复（`fix/window-controls` → `d066605`，分支 HEAD `e9cedac`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0；1 P1 + 7 P2，修复后复核通过）。

- 根因：三处 `set_native_titlebar_visibility(false)` 藏掉原生标题栏，`title_bar()` 自画无交互圆点，标题栏不能拖。修法：恢复原生红黄绿（`traffic_light_position (16,18)` 落入 52pt 栏）、删圆点、`--script`/`--capture` 同样保留原生按钮；关窗（`on_window_should_close`）与 ⌘Q/Quit 菜单走未保存面板（逐标签 `plan_exit`：Save/Discard/Cancel），干净直接关/退。
- **P1-1（已修）**：退出原依赖「下一帧渲染」执行，窗口最小化/隐藏/被完全遮挡时 display link 暂停、⌘Q/Quit 无响应（回归）。改为同步执行（`quit_from_menu`/`discard_pending` 直接 `remove_window()`/`quit_app(cx)`；`Saved` 异步路径用记住的 `window_handle()` 立即执行），`main.rs` 加全局 `Quit` 回退（无活跃窗口时从 `cx.windows()` 找 Workspace）；6 个不依赖渲染的 Workspace 级测试。
- **P2（已修）**：最后窗口关闭与 ⌘Q 统一 `quit_app`（`--stats` 一次）；退出关闭全部标签 backend；换对话框取消 armed Save As 续作；`docs/E2E.md` 写明外部 `NSApp terminate:` 绕过面板的已知限制；证据/基线 provenance 补齐；worktree 完整 workspace 门禁 GREEN（reviewer 在 committed HEAD 重跑关键项）。
- **残留（issues 24–27）**：未解锁会话的真窗口复验（最小化→⌘Q、遮挡时 Quit、Save/Discard 点击、标题栏拖动/双击/pill）；`e2e-p2` 第 86 步超时（main 基线同样复现，既有问题）；外部终止限制。

## 追加：国际化 i18n（Wave 5，`team/i18n` → `0bef378`，分支 HEAD `50555d0`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0/P1；1 P2 + 若干 P3，修复后复核通过，剩余文字项收尾提交后合并）。

已核对通过：`enum Key` 399 × 四语穷尽 `match`（无通配臂）；占位符 71 个带格式 key 四语同序、说明符一致、`tf!` 实参逐处匹配；`Key::ALL` 改宏生成 + 穷尽覆盖测试；`app.language` 默认 `system`、校验规范大小写、`Settings` 测试；`Lang::from_locale` 纯函数映射（zh-Hans/zh-CN/zh-SG/裸 zh、zh-Hant/zh-TW/zh-HK/zh-MO、ja、en、其它→None→En）；`sys-locale = "=0.3.2"` 精确版本、只多一行 lockfile、MIT OR Apache-2.0、app 仍 `forbid(unsafe_code)`；26 条 settings doc 与 `editroom-settings` 逐字一致；59 条命令 + 5 菜单 + 动态 Captions 全覆盖；三处结构化改造（`captions_removing`、`toggle_chip(is_audio)`、`status_hold`）与旧英文判断等价；热加载 + 菜单重建（`CommandStates` 含 `Lang`）；CJK `FontFallbacks`、`label_tracked` 跳过非 ASCII、日文标签列加宽/设置换行/Magic 滚动；四语离屏截图 36 张 + 四语真窗口 core 6 镜头 24 张（2940×1846，stable 口径）；旧 E2E 只加固定 `app.language=en` 的 2 步，未放宽断言。

- **P2-1（已修）**：日文未保存对话框语法错（`ja.rs` `{}の前に` → `{}前に`），截图重拍。
- **P3（已修）**：转录术语统一（转录/轉錄/トランスクリプト，含 4 处 settings doc 残留）；日文 Magic 统一「マジック」；`Untitled` 显示标题本地化（数据值/默认文件名保持英文并写明）；Search 状态布尔本地化（是/否/はい/いいえ）；`status_hold` 收进 helper 统一清零；措辞打磨（色温度/やわらかさ/終点/由来/ファイルなし/淡入淡出/剪辑工具/去空格）；`docs/I18N.md` 28pt 与 `LANGUAGE`；`docs/SETTINGS.md` 去掉「文本可编辑」；证据在干净提交上重跑（`uncommitted files: 0`、`lock state: unlocked`）；`onscreen-capture.sh` 加 `ONSCREEN_LANG`（默认 en，非法值 rc 2）。
- **未验证/限制（记 issue 28/29）**：译文为模型产出未经母语者校对；后端 crate 文本与 Magic 计划行等首批英文；Linux/Windows 字体 fallback 与 `system` 运行中跟随未真机验证；四语真窗口只 core 6 镜头、抽样目检。

## 追加：issue 27 真窗口复验（`test/verify-win27` → `c4a0672`，单提交 `ef9957b`）

评审结论：**ACCEPT WITH CHANGES → 修复后……** 合并前发现并处理：初版证据 `00-environment.txt` 含 ToDesk 设备 ID、远控对端 IP、用户名与另一会话命令行（P1）；脱敏后复核又指出未脱敏的旧 blob 仍在分支祖先——分支未推送，作者把分支压成单个干净提交（`ef9957b`，可达历史 grep 0 命中）后再合并。`docs/issues/README.md` issue 27 由 Leader 回填。

- 真窗口 PASS（AX + `postToPid` 键盘，解锁会话）：最小化→⌘Q（干净退 / 脏保持+面板）、全屏遮挡且非活跃时 Quit 菜单/⌘Q（同上）、未保存面板 Save 用 Enter（已保存 `.room`：1→2 media refs、sha 变、退出 rc=0；未命名：Save As 写出后退出）、Escape 取消、原生三按钮枚举/最小化/缩放/红关/红拒脏。
- **未做到（环境阻塞）**：Discard 与 Save 的鼠标点击、标题栏拖动/双击缩放/pills 点击——ToDesk 远控会话在 session 级 tap 装了带鼠标 mask 的 defaultTap，合成鼠标事件到不了窗口（推断，未做停 tap 对照；键盘 postToPid 可绕过）。记 issue 32；两条既有观察记 issue 30（Save As 相对路径按 cwd）/31（Discard 无键盘路径）。
- 证据：`docs/evidence/p2/wave4-wincontrols/unlock-verify/`；未改产品代码。

## 追加：issue 29 i18n 跟进（`team/i18n-followup29` → `a6d68ee`，分支 HEAD `c20b560`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无 P0/P1；4 P2 + 2 P3，修复后复核通过）。

已核对通过：`i18n/magic.rs` 对 `MagicEdit` 全部 25 变体与相关枚举穷尽（新增变体编译失败），英文格式与 `describe_edit` 逐项一致（除 P2-2 已修）；provider 注记按结构化 provider 名本地化、Search 状态改由 UI 从结构化 `ProviderStatus` 组装（旧英文串逐分支一致，无回归）；`ensure_magic_localized`/`ensure_provider_statuses`/`search_lang` 在语言切换时重建不丢状态；`follow_language` 纯函数 + 每 20 tick（≈3 s）轮询 + `refresh_windows` + 菜单 `CommandStates.lang` 重建，与设置热加载同规则无冲突；无新依赖、`forbid(unsafe_code)`、无 env 开关；`linux-i18n-capture.sh` 外盘守卫/容器内安装/隔离设置；Linux 四语 PNG 与 log 一致、目检无豆腐块、干净提交重跑 md5 相同；四语全量上屏 56 张/35.39 MiB 与 REPORT 一致、sha256 抽查一致、`uncommitted=1` 说明诚实；范围/无凭据/署名/api-snapshot（+9 行）/dup-ledger 核对通过。

- **P2（已修）**：日文 `MagicLinePlacedClip` 语义改为「起点 + 时长」；英文 Grade 标签回归（新增 `MagicLineGradeSaturation`/`Temperature`，en 恢复 Saturation/Temperature，检查器短标签不动，Key 488→490）；`docs/I18N.md` provider Check 未译清单收窄（前缀已本地化，仅 `{probe error}` 英文）；日文 Zoom 句式改通顺。**P3**：繁中 MagicLineType 用「」、Linux 脚本头注明不 stop colima；复核残留：ja `色温度`、I18N.md 重复括号（收尾提交 `c20b560`）。
- **证据**：`docs/evidence/p2/i18n/linux/`、`onscreen-full/`、`e2e.log` 刷新（HEAD `d7118c5`、uncommitted 0）、`flake-hunt-followup29*.log`。
- **未验证**：真实切 macOS 系统语言（未改系统设置）；Windows CJK；Settings/MCP/未保存面板四语真窗口镜头；译文未经母语校对（issue 28/33）。
## 追加：主界面死控件接线（`team/ui-wire6` → `b0f6638`，分支 HEAD `db34e19`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（无遗留 P0/P1；修复后最终复核 ACCEPT）。

背景：Owner 反馈「语言切换正常，但界面上好多功能都不能用」。审计确认一批已渲染控件无 handler：媒体头部 Text/Solid、轨道头 `+ 视频/+ 音频` 与 M/S/眼/锁/增益药丸、lanes `+ 轨道` 条、fade 手柄/gain 线拖动、两条分隔条。

- **接线**：Text/Solid → `addText`/`addSolid` 命令；轨道头加轨 → `addVideoTrack`/`addAudioTrack`；M/S/Eye/Lock → `Editor::set_track_switch`（一步 undo）；音频增益药丸水平拖动（原版 `GainPill` 0.15 dB/pt、3 pt 起步、−60…+12 dB、0.1 取整，松手一次 `set_track_gain`）；lanes `+ 轨道` 条改为点击（4 pt 容差）才加轨；fade 手柄拖动（`snap_frame`+clamp，预览，松手一次 `set_fade(..., None, None)` 保留 curve）；gain 线拖动（`gain_norm`/`gain_db`，−60 dB 下限，预览，松手一次 `set_clip_gain`，并补画原先缺失的 gain 线）；分隔条回到原版 1 pt 布局线 + 9 pt 透明命中带（拖动改 `set_library_width`/`set_timeline_height`）。
- **P0-1（已修，既有缺陷）**：真实 GPUI 派发下 lanes 的 `on_mouse_up_out`/`on_mouse_up` 先于 root 的 `on_mouse_up` 触发并无条件 `mem::replace(&mut self.drag, None)`，把 root 归属拖动（新 TrackGain 及**既有的 inspector Slider/Wheel/导出 Reframe**）吞掉——真实鼠标拖完滑块松手不落值。修法：`lanes_up_core` 仅在 `is_lanes_drag`（Trim/Move/Marquee/Scrub/Fade/Gain/NewTrackZone/Marker）时接管；回归测试按真实顺序先 `lanes_up_core` 再 `root_mouse_up_core`。
- **P0-2（已修，`77b1867` 引入）**：分隔条命中带 `.occlude()` 使 root 在带上不 hover，root 收不到 move/up → 拖动跳步、松手后仍继续改尺寸。修法：抽出 `root_mouse_move_core`/`root_mouse_up_core`，两条命中带自身也挂 move/up 并转调（带内由带、带外由 root，互补不双提交）。
- **P2（已修）**：`set_timeline_height` 上限改 `max(200, H−240)`；fade/gain 拖动不再改选中（原版不动 selection）；lanes `+ 轨道` 条不回再在 mouse-down 加轨；i18n 术语统一（淡入淡出）；`set_track_gain` 拒绝非音频轨、无工程错误优先；`TrackGainPreview` 结构体化；测试 scratch 清理。
- **未做/后续（记 issue 34）**：gain 线 hover 高亮、双击归 0 dB、拖动数值气泡、GainPill 单击输入数值。
- **未验证**：真实上屏窗口鼠标端到端（本机 ToDesk 远控会话吞合成鼠标事件，见 issue 32）；逻辑由 core 级测试（真实派发顺序）与离屏/门禁覆盖；`smoke.sh` 仅验证渲染非空。

## 追加：标记面板与拖动（`team/ui-marker6` → `273f75c`，分支 HEAD `c7b67cf`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**（两轮 P1 修复后终审 ACCEPT）。

- **editor**：`rename_marker`/`set_marker_tint`/`move_marker`/`end_live_edit`；照原版 `live`/`commitLive` 延迟提交：连续改名/一次拖动合并为一步 undo，改回起点不入栈、不置 dirty；`can_undo/can_redo` 计入有差异的待提交 live；保存（`finish_save`，revision 匹配时）先结算 live 再清 dirty。
- **app**：标尺 marker 单击 → seek + 打开标记面板（MARKER 标题/时间码、名称输入框 `TextFocus::MarkerName`、6 色点用原版色值 `0xEDEDEA/F2B33D/6CC08B/5B9BF0/B07CF0/F0503C`、删除、多标记时列出全部行可切换）；按住移动超 3 px → 拖动改时间（6 px 吸附到其它 marker/0/in-out/clip 边/playhead + `snap_frame`，⌘ 关吸附，拖动一步 undo，跨 lanes/分隔条带/根松手只结束一次）；`ShellRequest::EditMarker` 打开面板（原 “marker editing panel not implemented” toast 移除）；Esc/Enter/点别处（含分隔条带）/打开其它对话框或侧面板/切 tab/打开工程/undo 移除时关闭；后端 trait 增 marker 方法；`--script drag-marker <index> <to>`（含命中 id 与 3 px 阈值校验）。
- **P1-1（已修）**：live 合并会话改回原值时曾留空 undo 步并误置 dirty → 延迟提交后修正（含 `dirty_before`）。
- **P1-A（已修）**：保存不结算 open live → 保存后改回会话起点时 dirty 误清、内存与磁盘不一致且关窗不提示 → `finish_save` 先 `end_live_edit()`。
- **P2（已修）**：面板焦点转移统一走 `set_text_focus_core`（打开对话框/导出/侧面板先关面板）；tint 表单一来源 `view_model::MARKER_TINTS` 并加 round-trip/顺序测试；色值对齐原版；窄面板 ja 删除文案截断；`root_mouse_move_core` 传 `platform`（⌘ 关吸附跨分隔条带一致）；`splitter_down_core` 走 `root_mouse_down_core` 关面板；零帧率 Add Marker 先结算 live；清理残留错位注释与不可达的 lanes Marker 臂。
- **合并**：与 `team/ui-wire6` 均改 `content.rs`/`state.rs`/`backend*.rs`/`i18n/*`；`team/ui-marker6` 两次普通 merge 吸收 main（`f0e04e8`、`8903559`），两套逻辑并存；i18n Key 并集 496；`docs/api/PUBLIC-API.md` 重生成。
- **未验证/限制（记 issue 34）**：自动提交仍为「面板会话/拖动释放」粒度（无原版 0.8 s 空闲提交）；真上屏窗口鼠标拖动与 ja 窄面板仅离屏 E2E + 单测验证；`hit_test` 仅标尺命中 marker（轨道内淡线不可点）。

## 追加：Wave 7 — issues 34–37（`library-track7` → `19cbc09`、`captions-engine7` → `c0257fa`、`ui-polish7` → `946aeb7`、`export-formats7` → `586156e`、`captions-ui7` → `e62f2bc`）

Owner 目标：做完 issues 34–38。四路并行 + 字幕 UI 收尾一路，每路独立评审、P0/P1 退修、干净 main 门禁后合并推送（`19cbc09` → `c0257fa` → `946aeb7` → `586156e` → `e62f2bc`，各带证据提交）。

### `team/library-track7`（issue 36；分支 HEAD `3878b92`）— ACCEPT WITH CHANGES → 修复 → ACCEPT
- 引擎：typed `Project.folders`/`hiddenMedia`（原版键、relativePath stamp/resolve、prune）、`MediaTree`、`remove_assets`/`remove_folder`、`reload_assets`（clip 拟合、失败保留）；复用既有 `rename_track`/`remove_track`/`set_duck`/`match_sequence`；4 个 Project helper 收紧 `pub(crate)`。
- app：通用自绘 `context_menu`（库项/文件夹/面板/轨道头、一级子菜单、边界翻转、Esc/点外面关闭）；库项菜单（Locate…/Add to Timeline/Match Sequence to Clip/Show in Finder/Reload from Disk/Delete 含 clip 使用确认与一步 undo）、文件夹树/面包屑/过滤/删除、`app.mediaLayout` 设置键（thumbnails/list）、轨道头显示名/双击内联重命名 `TextFocus::TrackName`/右键菜单（Rename/Clear Name/Duck Under 子菜单/Add/Delete Track）、`reveal.rs`（Unix `open -R`、Windows `/select,"…"`、Linux `xdg-open`→`gio open`，`OsString`、`spawn`+reaper）；`Key` 540→538（删 2 未用 key）。
- 评审：P1 文件夹内搜索未限定子树；P1 内联重命名点标尺/分隔条/marker 面板后被中断且丢草稿；P2 Esc 被文本焦点截胡、确认删除面板不拦下層、Windows 引号、reload 后静帧/搜索缓存、MediaTree 重复等。修复 `b859181` 后复核发现 `.occlude()` 加到 `export_overlay` 挡住根 mouse-move/up 导致导出裁剪框拖动失效（P0，issue 7 回归）+ P1 聚焦空搜索框被当成搜索；修复 `3878b92`（去掉 export_overlay occlude、`search_active` 只看查询）→ ACCEPT。
- 未做：文件夹磁盘操作（Locate…/Reload Folder from Disk/导入文件夹/bookmark/syncFolders）记 issue 39；列表行/搜索 `place` 行视觉未真窗口核对。

### `team/captions-engine7`（issue 35 引擎/渲染/转写；分支 HEAD `23a5c22`）— ACCEPT WITH CHANGES → 修复 → 复核 P0 → 修复 → ACCEPT
- 编辑器 `set_caption_style`/`reset_caption_style`（保留 shadow/x/y）/`set_captions_hidden`/`set_caption_text`/`remove_caption_track`，样式/文本共用 live key `"caption"`（`end_live_edit` 一步）；app 转写 worker（复用 `editroom_analysis` whisper + `TranscriptStore` 缓存、has_audio 跳过、离线重扫、与 Search 进程内 single-flight、部分失败进 notes）；`CaptionsView`/`CaptionStatusView`；预览 4 元组缓存键含 caption overlay；导出 `RenderSpec.captions`/`ComposedExportOptions.caption_blocks`（app 视频导出 + MCP）；`script caption-*` 动词与 `script_state.captions`。
- 评审：P1 字幕画在 reframe 裁剪前并按画布坐标算（竖屏/方形字号 1.78× 且被裁、reframe 偏移字幕出画）；P1 对齐锚点/帧内夹紧/0.86W 按词换行缺失；P2 TextCache 64 整帧可达 2GB、Reset 语义、live 合并、失败 notes、无音轨/重复转写、导出旧 blocks、shadow 脚本。修复 `a5dfde4`/`980421f`/`d669e35` 后复核发现 `composite_region` 给 `composite_image` 调用方重复加 `bx0/by0`（P0：带 mask/绿幕/颗粒/投影的层被错位裁切）+ 离线资产恢复在线不重扫（P2）；修复 `291fe0d`（`image.get(x-left, y-top)` + 2 个回归测试）/`71c14c9`，合并 main `23a5c22` → ACCEPT。

### `team/ui-polish7`（issues 34 + 37 非导出；分支 HEAD `9dfa6e8`）— ACCEPT WITH CHANGES → 修复 → 复核 ACCEPT（含两轮残余/P1）
- issue 34：gain 线 hover 高亮 + 双击归 0 dB；fade/gain 拖动气泡；GainPill 单击输入 dB（`TextFocus::TrackGain`，3 pt 容差、`,`/`−` 清洗、0.1 取整、−60…+12 clamp）；marker 改名 0.8 s 空闲自动提交（现有 33 ms tick + 注入时钟）；`switch_tab`/关 tab 清理（`clear_transient_ui`、`discard_live_edit` 回滚半截 marker 拖动、每标签 `media_folder` 保留）。
- issue 37：预览缩放菜单（Fit/25/50/100/200%，per-tab，`project.width*zoom/scale_factor`，放大可滚动，时间线 zoomToFit 不受影响）；TabStrip 关闭/新建/右键 Close Tab/Close Others（`PendingAction::CloseTabId/CloseOthers`，复用未保存/SaveAs 流程，单标签也显示 `+`/`✕`/右键，单标签标题窗口居中 190 pt 截断）；Key +2。
- 评审：P1 TabStrip 越界盖右侧 pills 并抢点击；P2 Fit pill stopPropagation、单标签 +/✕、气泡按下即现、hover 随滚动/缩放、切 tab 拖动语义、toast 0 基、模态互斥。修复 `ac36490`；残余 P2 修复 `47b6587` 后复核发现单标签标题左偏 174pt（P1）→ 修复 `30691ec`（全宽居中 + 像素实测 1469.5 vs 1470）→ ACCEPT；再合 main `5a8828c`、`9dfa6e8` 双向 diff 复核 ACCEPT（Key 540）。

### `team/export-formats7`（issue 37 导出；分支 HEAD `0599c9a`）— ACCEPT WITH CHANGES（无 P0/P1，7 P2）→ 修复 → 三轮合并 main 复核 ACCEPT
- `editroom-project::fcpxml` 逐行移植 `FCPXMLExporter.swift`（resources/formats/assets/media-rep（Foundation 百分号编码 + NFD，新增固定版本 `unicode-normalization = "=0.1.26"`）、链接音视频合并 asset-clip、lane/gap/转场/title/solid/transform/timeMap/marker、30 fps 容差 quirk）；`editroom-export` 24-bit PCM 写出（48 kHz 立体声流式、半帧/超写守卫、−1.0→−8388608、取消、4 GiB 守卫、响度/true-peak/range）；`export.fcpxmlEnabled` 设置键（默认 false，Settings 开关，热加载）、`ExportUiOptions/ExportRequest.format`、面板格式轮转/条件行/摘要（FCPXML 按 range 裁剪统计+时长/fps；WAV 波形占位+大小估算）/扩展名随有效格式（含热关闭先 clamp）、`export_composed` 分派（视频导出仍带字幕）、`script export-set format`、e2e-p2 +14 步（WAV 头/ffprobe/ebur128、FCPXML XML 校验）与证据。
- 评审 P2：media-rep 反斜杠/NFD 与 Swift 不一致、FCPXML 摘要全量统计、WAV 预览显示视频帧、WavPcm24Writer 非整帧畸形/跨块半帧、热关 FCPXML 扩展名顺序、E2E 文档步骤区间/虚假断言、24-bit 满幅负端 1 LSB。修复 `f73cbde…ac73cbd` 复核 ACCEPT；合并 main `12cd264`/`4ba56a1`、`8e19a33`/`cfc5e6c`/`557c8d6`、`a7c2150`/`0599c9a`（Key 554→556）均复核 ACCEPT。
- 未验证：FCPXML 未在 Final Cut Pro/Resolve 实机打开；Windows 路径/覆盖未实机；24-bit 未与 AVAssetWriter 逐样本比对。

### `team/captions-ui7`（issue 35 UI；分支 HEAD `d9783ef`）— ACCEPT WITH CHANGES → 修复 → 复核新 P1 → 修复 → ACCEPT
- 时间线 C1 字幕轨（`YLayout::with_captions`/`TimelineGeometry` 字幕行 30+1 位于视频区上方、`HitTarget::CaptionRow`、lanes 画块/选中/hidden/截断/空轨提示、`header_cells` 驱动轨道头列与 lanes 逐段对齐、C1 头眼睛/点击聚焦/右键菜单）；交互（单击/⇧/空白清空+框选/双击选中+seek 中点+聚焦文本框/点 clip 释放/Delete 删所选字幕词一步 undo、选择状态与 undo/切 tab/块消失同步）；检查器 Caption 文本 live 编辑（Enter/失焦提交、Esc `discard_live_edit`）、Style（Font/Weight/Size 对数 28..400/Tracking/Align/Words/Text/Highlight/Outline 颜色/Style Reset 保留 shadow/x/y/状态行+notes）、Shadow/Transform 折叠区与 reset；i18n +41 keys（合并 export 后总 597）；script 动词 9 个 + `ui.caption_*`；`scripts/e2e-captions-ui.sh` 假 whisper 离屏 7 张（en/zh-Hans/ja）证据 `docs/evidence/p2/captions-ui7/`。
- 评审：P1 轨道头列重复 corner（26pt）+ 定高单元被 flex 压缩 → C1 头比行低 19.5pt、A 行偏 16–28.5pt（证据截图可见）；P2 改字中动样式合并 undo 且 Esc 失效、Font/Color Apply 用未聚焦陈旧缓冲/错目标、点别处不 blur 字幕字段。修复 `33cf4f2`（`header_cells` 由 YLayout 产出、去 corner、全 `flex_none`，实测 0 px 偏差）/`38f3927`（`commit_caption_text_edit_if_focused`、`CaptionColorApply(target)`+聚焦守卫、`caption_field_bounds` click-outside blur）/`2e8ffde`；复核发现新 P1：真实鼠标双击字幕块时同事件冒泡到 root 的 click-outside blur 清掉刚聚焦的文本框（`in_timeline` 跳过 lane/ruler 内 blur）→ 修复 `2493f89` + 证据刷新 `d9783ef` → ACCEPT。合并 main `4bf2a63`（Key 597、caption mock `in_point/out_point`、PUBLIC-API 重生成）。

### 最终门禁
- 各合并后干净 main 门禁：`19cbc09` 1198 passed → `c0257fa` 1225 → `946aeb7` 1243 → `586156e` 1264 → `e62f2bc` 1282 passed / 0 failed / 4 ignored，10/10 exit 0，已推送 `origin/main`（`ec2dc44`）。

## 追加：issue 38 — Linux Xvfb 真窗口真实输入验证（`docs/evidence/p2/wave6-ui/`）
- macOS 本机 ToDesk 远控会话的 session defaultTap 拦截所有合成鼠标（本轮再测 postToPid / annotated / hid 三种，均到不了 GPUI 窗口），不终止远控；改在 colima 容器 Xvfb 1600×1000 上用 `xdotool`（XTEST）操作正常模式（非 `--script`）的 `editroom-app --features evidence`（源码 `main` `ec2dc44`），按 Ctrl+S 落盘读回项目 JSON 断言 + 根窗口截图像素测量。
- 17/17 PASS：轨道头 M/S/眼/锁（muted/solo/hidden/locked）、增益药丸拖 +20px→gainDB 3.0、Exposure 滑块拖→0.94、Shadows 色轮→{0.517,−0.742}、淡入手柄 +30px→fadeIn 1.1333、增益线 +15px→−26.9 dB、标记面板+名字标签拖动→time 2.0、竖向分隔条 +40px（边界 314→354）、横向分隔条 −30px（片段顶 766→736）且松手不粘滞、`+ 视频`/`+ 音频` 各加一轨、导出 Vertical 裁剪框拖 +40px（457/570→497/610）且松手不粘滞。
- 证据：`docs/evidence/p2/wave6-ui/{REPORT.md,verify.sh,prep.sh,verify.log,verify-run.log,shots/*.png}`。残余：macOS 原生窗口层的真鼠标复验仍需人工（issue 32 同因）；字幕 UI 鼠标交互不在 issue 38 清单内（离屏 e2e + core 测试覆盖）。

## 追加：Wave 8 — issues 14–16、17–21、23、25、30、31、39（2026-12-21）

Owner 目标：继续推进。四路并行（分析取消/skim、小项合集、文件夹磁盘操作、音频导出/HEVC seek），每路独立评审、P0/P1（及 P2）退修后复核 ACCEPT，合并 `--no-ff` 到 main，干净 main 门禁 10/10 后推送 `origin/main`。证据/文档回填见 `docs/issues/README.md`（残余并入 issue 41）。

### `team/audio-cancel-skim8`（issues 15、16；分支 HEAD `5b3c853`，合并 `8acb61b`）— ACCEPT WITH CHANGES → 修复 → ACCEPT
- `editroom-analysis`：新增 `CancelToken` 并贯穿 whisper/tagger provider、store 与等待循环（杀进程组 / Windows `taskkill`、回收无僵尸）；HTTP tagger 读循环 50 ms 轮询 token、共享 deadline、取消优先；`AnalysisError::Cancelled`；取消的调用不写缓存。app：关闭/重建/重置/取消时丢弃 `SearchJob`/`CaptionJob`，构建 provider 前先查 token；`transcribe_serialised`。
- app：开 `app.audioScrubbing` 时 skim（`hover_lanes_skim`）经现有 `ScrubAudio` 限频出声（`--script` hover 保持静音）；新增 `app.playFromSkimmer` 设置键（默认 true、热加载、Settings 面板，设置共 29 键、Key 598），`start_playback_with(bool)` 决定从 skimmer 还是播放头起播。
- 评审：P1 测试依赖真实用户设置（`app.playFromSkimmer=false` 时 rc 101）→ 测试改用 `start_playback_with(true)`；P2 HTTP cancel 覆盖、取消优先于返回、脚本 hover 静音、docs/helper 修正。修复 `176618f`/`113fb85`/`5b3c853` → ACCEPT。门禁 1296 passed。

### `team/small-fixes8`（issues 14、18、19、20、23、25、30、31；分支 HEAD `309045d`，合并 `a32d86c`）— ACCEPT WITH CHANGES（无 P0/P1，9 P2）→ 修复 → ACCEPT
- #30：`project_io::resolve_save_path`——Save As 相对路径按工程文件所在目录或 `$HOME` 解析（绝不按 cwd），拒绝 Windows 盘符相对路径；CLI/脚本 `--save` 保持 cwd 语义，stderr 打印解析后的路径；docs/E2E 同步。
- #31：未保存面板 ⌘D/Ctrl+D 经同步 `perform_exit`（与 Discard 按钮同一路径）；`handle_key_core(window, app)` 签名。
- #14：`probe_addresses_with`/`run_provider_check_with` 可注入 connect 闭包，探测测试用假 probe、不再依赖 loopback 端口。
- #18：cube 缓存 thread-local（40 条）；HEVC 输出格式缓存 key 含 ffmpeg 绝对路径且只缓存 Ok；解析显式 `-loglevel info` + 单测。 #19：换色夹具显式 `scale=out_color_matrix=…:out_range=tv`。 #20：假 CLI 脚本先写临时文件再 chmod + rename（共享 helper + 其余四处），修 virtiofs `Text file busy`。
- #23：`check-spike-tables.py` 覆盖内置扬声器表（读 `spike-b-live-builtin.log` 的 `RESULT_ROW`/`RESULT_JSON` 逐格核对，标签精确/后缀规则；README 漂移 `+0.02`→`0.02` 对齐）。
- #25：根因是 range 导出仍合成整条时间线 → 只合成请求区间（`t = range_start + frame_time(i)`）、mux 不再 seek；真实 ffmpeg 红/绿内容测试；脚本等待 180→300 s；干净树 e2e-p2 run3/run4 exit 0（锁屏走离屏路径，provenance 已记录），证据 `docs/evidence/p2/wave7-small-fixes/`。
- 评审 P2：Windows 测试路径与 `C:foo.room`、CLI `--save` cwd 语义、range 内容断言、#31 同步路径、#23 标签规则、证据 provenance 等；修复 `c5b635e…309045d` → ACCEPT；门禁 + `check-spike-tables --check` + e2e-p2 ×2.

### `team/folders-disk8`（issue 39；分支 HEAD `612039a`，合并 main `75aab12`，合入 main `6e9ab8d`）— ACCEPT WITH CHANGES → 多轮修复 → ACCEPT
- `editroom-project/src/folders.rs`：`Folder::media_files`、`is_package`/UF_HIDDEN/包过滤；`editroom-editor/src/folders.rs`：`locate_folder`、`reload_folder`、`sync_folders`、后台 `FolderJobContext::plan`/`apply_folder_plan`（应用前按当前状态重校验）、`scan_import_paths`、`validate_locate`、stamps/reopenReturned；`editroom-media/src/bookmark.rs`：macOS NSURL bookmark（复用 `objc2-foundation =0.3.2`，新增 `base64 =0.22.1`），`normalize_resolved_path` 把 `/private/{tmp,var,etc}` 归一到 `/{tmp,var,etc}`。
- app：backend `io`/`media_io` 双槽，`poll_io` 先应用文档 I/O 再处理媒体作业，Open 成功丢弃旧 receiver，import/folder job 守卫 `io.is_some() || media_io.is_some()`，`--capture` ready 要求两槽皆空；`DialogKind::LocateFolder` + 缺失 banner/等待/警告 toast、`observe_window_activation` 触发的同步；library 文件夹交互；MCP `import_media` 用 `Folder::media_files` 并报不可读根目录；i18n +13 keys（合并后 Key 611）；`editroom-editor/tests/folders.rs`。
- 评审：P1 bookmark `/private/tmp|var` 拼写、P1 UI 线程扫描 → plan/apply + 后台；第二轮 P1 `poll_io` 顺序/Open 竞态 → 先 io 后 media + 守卫；另修 stale sync plan 复核、`--capture` ready、`/private/etc`、MCP 不可读根目录。`612039a` ACCEPT；合 main `1d10b93` 冲突（Key 610/598→611、docs/I18N、PUBLIC-API 重生成）`75aab12` 复审 ACCEPT；干净 main 门禁 1348 passed / 0 failed / 4 ignored。

### `team/media-export-path8`（issues 17、21；分支 HEAD `b6d00a7`，合并 main `da62398`/`7b1d020`，合入 main `bc23f9d`）— ACCEPT WITH CHANGES（无 P0/P1，6 P2）→ 修复 → ACCEPT
- #21：app 合成导出音频改走 `render_audio_wav` 流式（混音 scratch 落输出目录，成功/错误/取消清理）；`editroom-media` 公开 `AudioStream`/`AudioChunk`/`ClipAudioReader`；`editroom-export` 去掉 `DecodeKind::Whole`，压缩源（AAC/MP3/FLAC）顺序流式解码（10 s 窗口）、voice-isolation 三趟流式（`editroom-audio` 新增 `NoiseProfiler`/`VoiceLevelAnalyzer`/`VoiceIsolationMixer`），与旧整段实现逐位一致（legacy 对比 12 s+ AAC/MP3/FLAC/voice-isolation）；读取器/分析惰性建立、片段读完释放；顺序窗口计入 48 MiB LRU 预算。证据 `docs/evidence/p2/media-export-path8/`：600 s AAC×2 活字节 36.3 MiB、进程最大 RSS 57,769,984 B≈55.1 MiB、WAV 219.73 MiB、−14.0 LUFS；400 重叠 2 s AAC 峰值 65.2 MiB、400 个 1 s 片段 9.4 MiB。
- #17：`VideoDecoder` seek 探测落点首帧；若在目标之后（open-GOP CRA 前目标：dts ≤ 目标而 pts > 目标）回退到前一个关键帧（初始落点 + 最多 `MAX_REWINDS=4` 次回退）；open-GOP 夹具缓存命中时也校验、非 open-GOP 删除重建；解码测试按半帧容差比较。
- 评审 P2：惰性 reader/释放/muted 不打开（新 `streaming_clip_budget.rs`）、顺序缓存释放与记账、REPORT 数字与 `memory.log` 逐字一致（RSS 57,769,984 B）、夹具重校验/容差/`#[ignore]` 夹具测试、`MAX_REWINDS` off-by-one、voice-isolation 重复实现分工声明 + `StreamStft::drop_consumed` 游标化；修复 `49ad19c`/`00536ad`/`884091e`/`b0ce089`/`b6d00a7` → ACCEPT；合 main（`export_composed.rs` 测试冲突保留双方：#25 range 导出 + #21 流式音频；PUBLIC-API 重生成）`da62398` 复审 ACCEPT；干净 main 门禁 1357 passed / 0 failed / 6 ignored。
- 未验证（issue 41）：SIGKILL 残留溢出文件为已知限制；30 min/1 h 压缩源未单跑；open-GOP 仅软件后端实测（VideoToolbox 未测）；顺序流向后越窗/被淘汰后重开为防御路径未测性能；app 导出测试仅 1 s 源。

### 最终门禁
- 逐次合并后干净 main 门禁：`8acb61b` 1296 passed → `a32d86c` → `6e9ab8d` 1348 passed → `bc23f9d` 1357 passed / 0 failed / 6 ignored，10/10 exit 0；证据 `docs/evidence/gates/`（`eb7638f`、随本轮文档提交）。

## 追加：Wave 9 — issue 40 残余（字幕 UI、导出/取帧、界面外壳）、issue 22/41、以及应用图标（2026-12-21）

Owner 目标：继续推进（期间 Owner 直接要求「app 加个图标」）。五路并行（字幕导出/取帧、界面外壳、misc、字幕 UI、应用图标），每路独立评审、P0/P1/P2 退修后复核 ACCEPT，逐路 `--no-ff` 合并到 main，干净 main 门禁 10/10 后推送 `origin/main`。

### `team/caption-export9`（issue 40 导出/取帧；分支 HEAD `aef9796`，合并 `61c4afc`）— ACCEPT WITH CHANGES（无 P0/P1，2 P2）→ 修复 → ACCEPT
- `editroom-analysis::captions`：共享转写/排版管线（`caption_transcripts[_with]`、`caption_blocks[_with]`），替换 MCP 私有 `caption_transcripts`；`Editor::render_preview_at_with_captions`（`caption_overlay` → `RenderSpec::captions`，预览缓存键含 overlay）。
- MCP `get_frame` 绘制字幕（工具仅改描述）；magic `composed_export_options` 带工程 `caption_blocks`（两条 `--export` 路径，隐藏轨跳过不加载转写）；app headless `--export` 有可见字幕块时走合成导出（保留 in/out 范围），否则原简单路径。
- 评审 P2：缓存转写 + provider 不可用时误报「无字幕」（magic 文案 / MCP note）→ 仅在 `blocks.is_empty()` 提示；headless 补 in/out 范围与「无转写回退简单路径」测试（红→绿）；修 `b24975b` + 证据 `aef9796` → ACCEPT；门禁 1366 passed。

### `team/ui-shell9`（issue 40 界面外壳；分支 HEAD `8523d2b`，合并 `a85c90e`）— ACCEPT（无 P0/P1）→ P2 修复 → 复核 ACCEPT
- 新增 `tooltip.rs`（复用 GPUI `StatefulInteractiveElement::tooltip`/`prepaint_tooltip`，不新建覆盖层、无 occlude）+ `widgets::hover_bg`；接入轨道头 M/S/眼/锁、C1 眼睛、预览 Fit；TabStrip “N more tabs” 溢出菜单（移植原版可见段算法，复用 `context_menu`，`UiAction::SwitchTab`）；`folder_cache::DirCache` 缓存链接文件夹 `is_dir` 并在各刷新点失效（切 tab/导入/文件夹作业/激活/OpenFolder 等）；reveal 补 Linux/Windows 命令构造测试并修 Linux 裸相对文件名 `xdg-open ""` → `.`；离屏视觉证据 7 图 `docs/evidence/p2/ui-shell9/`。
- P2 修复 `7b26b12`：切 tab 关闭活动 tab 同步清后端文件夹缓存、`Imported` 事件刷新 UI 缓存、溢出菜单 `menu_stays_open` 规则、tooltip 守卫补查 `.occlude_mouse(`；干净树门禁证据 `8523d2b`（1371 passed）→ 复核 ACCEPT；合并 main 后门禁 1380 passed。

### `team/misc9`（issues 22、41；分支 HEAD `4a195aa`，合并 `3fedf99`）— ACCEPT WITH CHANGES（无 P0/P1）→ 修复 → 复核 ACCEPT
- issue 22：`spikes/b-audio-sync/src/lead.rs` `LeadEstimator`——未显式 `--lead-ms` 时 lead = 最近 31 帧间隔中位数的一半（≥5 样本，否则 4.167 ms 兜底，flag 始终覆盖）；逐帧记录 `(lead, source)`，`live_lead_ms` 为测量窗口内中位帧的 lead、`live_lead_source` 取该帧来源；`refresh_ms`/`refresh_hz` 任意 live 样本即出值；`RESULT_ROW` 末尾追加第 16 列 lead（timer `-`），JSON 末尾新增字段；历史 15 列表与数字未改；`run_all.sh`/README/ARCHITECTURE 同步。
- issue 41：`Editor::open` 要求绝对路径，新增公开 `resolve_open_path`（与 `resolve_save_path` 共用核心：工程目录 → home，绝不 cwd）；app 打开前解析、失败不建 tab；CLI/脚本 `--open` 保持 cwd 语义并 stderr 打印；`editroom-magic --open` 绝对化；`DialogOpenHint` 四语更新；`docs/decisions.md` D-019。MCP `import_media` 结果新增恒存在 `warnings`（不可读子目录/条目，同时 stderr）；`Folder::media_files_reporting` 保持单一扫描逻辑。
- 评审 P2：短 live 窗口 `live_lead_source` 取中位帧来源（与 `live_lead_ms` 一致）、短窗口 refresh 字段、ARCHITECTURE 同步、README「三张」、示例路径 `absolute()`、D-019；修 `9aaf604` → 合 main `7c14dce` → clippy `5978a4e` → 证据 `4a195aa` → 复核 ACCEPT；合并 main 后门禁 1397 passed。

### `team/app-icon9`（Owner 要求「app 加个图标」；分支 HEAD `85f9dba`，合并 `29d1b9e`）— ACCEPT（无 P0/P1）→ P2 打磨
- 原版 AppIcon 全套（10 PNG + `Contents.json`，与原版逐字节一致，MIT 许可随附）入库 `crates/editroom-app/assets/app-icon/`，派生 48 px 与 `AppIcon.ico`（零依赖生成脚本 `scripts/gen-app-icon-ico.py --check`）。
- 新小 crate `editroom-platform`（唯一 `unsafe`：`NSApplication::setApplicationIconImage`，app 保持 `#![forbid(unsafe_code)]`；依赖全为 Cargo.lock 已有精确版本，无新下载）；app 内嵌 512/256 PNG，启动时在 `activate` 前设 Dock 图标，`WindowOptions.icon`（X11）；`build.rs` 仅在原生 Windows 构建用 `embed-resource` 嵌入 `.ico`（交叉编译不嵌入，已注明）。
- 打包：`package-macos.sh` 用 `iconutil -c icns` 生成 `AppIcon.icns` + `CFBundleIconFile`（实跑打包 exit 0、反解 10 尺寸、codesign/DMG 校验通过）；`package-linux.sh` 用真实 256 px 图标替换渐占位图并装 hicolor；`package-windows.ps1` 附带 `Editroom.ico`（注释说明图标实际来自 exe 内嵌资源）。Dock 截图证据 `docs/evidence/p2/app-icon9/`（裸启动显示 AppIcon；临时改 Dock autohide 已恢复为 1）；干净树门禁 1362 passed → 合并 main 后门禁 1402 passed。
- P2 打磨 `f328ddd`/`af15298`/`5f2f0c1`：生成脚本可执行位、Dock 图标调用移到 activate 之前、交叉编译/松散 ico 注释与 PLATFORM 同步。未验证：Linux 打包未重跑实拍、Windows 实机、Wayland 忽略窗口图标。

### `team/captions-ui9`（issue 40 字幕 UI；分支 HEAD `9870229`，合并 `b7ee11a`）— ACCEPT WITH CHANGES（1 P1 + P2）→ 修复 → 两轮合 main → 复核 ACCEPT
- 新增可复用 `text_input::TextInput`（←/→/Home/End/↑/↓、Shift 选区、⌘/Ctrl A/C/X/V、Shift+Enter 换行、Enter 提交、Esc 回滚、1–4 行折行随光标滚动）；FontPicker 弹层（搜索/滚动/System/✓/预览）；12 色色板 + hex；字幕块右键菜单（Edit/Delete Caption(s)/Remove Captions from Clip/Show·Hide/Delete Track）；标签省略号截断；`CAPTION` 段折叠；字幕滑杆拖动中 live 预览、松手一步 undo（拖前先提交文本编辑，两步 undo 分离；较 issue 文字「非拖动中实时预览」更贴原版）；`editroom-editor::remove_captions_from_clip`（按关联组、只统计有字幕的 clip、一步 undo）。
- **共享缺陷修复**：`context_menu::overlay` 卡片原在零尺寸非定位 flex 子项里，GPUI 实际不绘制——所有右键菜单打开但不可见；改为满窗绝对 wrapper（不加 `.occlude()`）。字幕 E2E 截图 sha 发现。
- 评审：P1 弹层/右键菜单卡片不拦截 mouse-down，点击穿透到下层（「Delete Caption」被 lanes 空白点清选择而静默失效；字体弹层点行带动下方 Size 滑杆）→ 共享 `block_popup_mouse_down`（bubble 阶段 stop_propagation，无 `.occlude()`）+ 真实 GPUI `TestWindow` 派发测试与源码守卫；P2 逐项修复：`OpenMenu::clear_bounds` 每帧清空、字幕弹层纳入 `close_popups_core` 与模态互斥、过期注释、`remove_captions_from_clip` 计数、块菜单分隔线 parity、粘贴仅在无 App 时回退内部剪贴板、dim 色板目标在 core/脚本双重拒绝、干净树门禁证据。修复 `5c06e2a` → 合 main `dead112`（96bd8bd）→ `7f4f398`（452efa2，Cargo.toml 两侧保留、PUBLIC-API 重生成、Key 623）→ `9870229` → 复核 ACCEPT。未做：文本框鼠标定位/拖选；残余见 issue 43；E2E 一次 `cmd-z` 偶发未复现（REPORT §5 留痕）。

### 最终门禁
- 逐次合并后干净 main 门禁：`61c4afc` 1366 passed → `a85c90e` 1380 → `3fedf99` 1397 → `29d1b9e` 1402 → `b7ee11a` 1423 passed / 0 failed / 6 ignored，10/10 exit 0（`123a8bb` 推送）；`editroom-media` pool 并行 flake 观察记 issue 42。

## 追加：Wave 10 — issue 42、issue 43 界面/媒体残余、issue 5 剩余 spike（2026-12-21）

Owner 目标：继续推进。四路并行（media flake、字幕/溢出/E2E cmd-z、长时音频与视频硬件验证、硬解与时间线画布 spike），每路独立评审、P1/P2 退修后复核 ACCEPT，逐路 `--no-ff` 合并到 main，干净 main 门禁 10/10 后推送 `origin/main`。

### `team/media-flake10`（issue 42；分支 HEAD `4ae9c27`，合并 `35698f5`）— ACCEPT（无 P0/P1，P3 备注）
- 根治 `editroom-media` pool 并行 flake：`steady_playback_allocates_no_frame_buffers` 与 `seeking_past_a_long_gop_recycles_the_skipped_frames` 原样搬入独立集成测试二进制 `crates/editroom-media/tests/pool_allocations.rs`（计数 `#[global_allocator]` 只在该进程生效，两测试 `OnceLock<Mutex<()>>` 串行；断言/阈值未变），`pool.rs` 留 3 个 FramePool 白盒测试，夹具复用 `tests/common::extra_clip`。
- 证据 `docs/evidence/p2/media-flake10/`：50 轮循环 ×2（`pool_allocations` 与 `editroom-media --lib`）0 失败、workspace test ×3（1423 passed）、干净树门禁 10/10；合并 main 后门禁 1423 passed。

### `team/caption-polish10`（issue 43 界面；分支 HEAD `646e8cf`，合并 `f304013`）— ACCEPT WITH CHANGES（P1 + P2 回归）→ 修复 → 复核 ACCEPT
- 字幕文本框鼠标：`caption_text_hit` 与绘制共用几何/折行/滚动窗口，点击定位光标、拖动与 Shift 点击选区（`DragState::CaptionText`，无 `.occlude()`/`stop_propagation`，脚本模式早退）；真实 `TestWindow` 与纯几何测试。
- TabStrip 溢出：`canvas_of` 记录实际 tab strip 宽度 + `shape_text` 实测 “N more tabs” 宽度（`tab_strip_visible_range_measured` 定点求解，仅首帧/测量失败回退 400/124 常量）。
- E2E `cmd-z` 偶发根因：`apply_folder_plan` 顶部无条件 `commit_live()`，空 Sync plan 完成时拆开 live 输入；修复为先把 plan 应用到暂存副本、文档确有变化才 `commit_live()`（同原版 `EditorModel.swift:1781-1782`）；app 侧「无链接文件夹跳过 Sync」的过度修法撤回（`plan_sync` 步骤 2/4 仍负责直接导入素材的 bookmark 重定位/同 stem 替换）并补回归测试。
- 评审 P1/P2 修复 `80a56f5`/`8df2757`/`d272238`；并入 main `69aa644`/`3e22fff`/`12714c0`；干净树门禁 10/10（1435 passed / 10 ignored），E2E 三次独立日志 PASS（13 shots）；合并 main 后门禁 1435 passed。

### `team/media-long10`（issues 41、43 媒体；分支 HEAD `2530759`，合并 `3e22fff`）— ACCEPT（无 P0/P1，4 条 P2 建议记 issue 44）
- 30 min / 1 h 压缩源（AAC 44.1 kHz×2，−14 LUFS）导出证据：活字节峰值恒定 36.3 MiB，进程 RSS 63.5 / 73.1 MiB，输出 659.18 / 1318.36 MiB，−14.0 LUFS / −6.03 dBTP；30 min 全量 86.4M 帧与旧整段实现逐位一致，1 h 前缀/尾段抽样一致（整段 legacy ~7 GiB 未跑，口径写明）；并发负载已记录。
- open-GOP HEVC VideoToolbox：硬件后端 engaged，4 个 CRA 前目标与软件 pts/像素一致。
- 顺序流淘汰修复（`bc3f92a`）：LRU 淘汰清空窗口导致 mixer 1–2 帧 forward 重叠被误判向后越窗 `restart()`，保留 2 帧尾部（`SEQUENTIAL_OVERLAP_FRAMES`），淘汰跳过只剩尾部的流；120/140 个 20 s AAC 分配降 8.6–9.5×，两单测红→绿。
- SIGKILL 临时文件清理评估后不做（并发导出/用户文件/删除规则保守，REPORT §4）；`legacy_render_audio` 移入 `tests/common`；干净树门禁 10/10（1426 passed / 10 ignored）；合并 main 后门禁 1426 passed。

### `team/spike5`（issue 5 剩余三项；分支 HEAD `916c383`，合并 `77a9538`）— ACCEPT WITH CHANGES（P1 测量污染 + P2）→ 修复/重测 → 复核 ACCEPT WITH CHANGES（单位）→ 修复
- `spikes/a-video-to-gpui` 加 `--hwaccel software|videotoolbox`（调用序列同 `editroom-media/src/hw.rs`）、逐帧 hw/sw 计数（静默回退 exit 3）、`--mode seek`/`--mode multi --streams 1/2/4`、readback 计时、峰值 RSS、XPC CPU、窗口丢帧；`RESULT_ROW` 追加 4 列（16 列）、`RESULT_JSON` 新字段；历史解析兼容（`run_all.sh`、`check-spike-tables.py` 仍绿）。
- 评审 P1：`seek`/`multi` 分支判断在 `Decoder::spawn` 之后，多起一个全速后台解码线程（multi 实际 2/3/5 路、seek CPU 被污染）→ 分支前移、`spawns_pipeline_decoder` 单测、`background_decoders` 必须为 0 并纳入 `spike5-tables.py` 校验；重测 seek（10 组）与 multi（18 组）。修正后：seek 调用 0.03–0.07 ms vs 软 5.4–29.4 ms（reach 硬解更慢，CPU 9.1–13.5% vs 464–816%）；multi 硬 1080p H.264 262→632→1212 fps、4K H.264 120→249→354、4K HEVC 153→322→356，CPU 9.8–29.5%，RSS 42–258 MiB（软 4 路 4K 1.40–1.68 GiB），1/2/4 路均成功；单解码器模式（decode/offscreen/60 s/realtime）沿用解锁轮次日志（47 条 RESULT_JSON 与旧日志逐键相同）。
- `spikes/c-timeline`（新独立 crate，无新外部依赖）：3 视频 + 3 音频轨、500 片段（标尺/片段/标签/filmstrip/波形/字幕行/标记/拖动播放头）；live 上屏 frame p95 1.07/1.33 ms、60.0 fps → 满足 §6「500 片段 p95 ≤ 20 ms」；离屏 unpaced p95 0.20/0.28 ms、60 Hz grid 1.44/1.92 ms 单列不混用。
- 片源：`gen_media.sh --long`（70 s 不循环 1080p30/4K30 H.264+HEVC）与 `--open-gop` 夹具；60 s 播放全 30.0 fps、`dropped_window=0`，三个 P1 片源硬解上屏 realtime 1800/1800 0 丢帧。
- 修复 `35aa3b0`/`8ec3d0a`/`1f4d8f1`/`0f40b96`/`916c383`（含脚本失败行列位、仅 exit 2 重试、XPC 0.03–1.11%、RSS GiB 换算 1.40–1.68、`HwVerdict`、`MultiTotals` open 标记等）；干净树门禁 10/10（1443 passed），`spike5-tables.py --check` 7 表逐格一致。未做：② 音频延迟物理校准（issue 3/U2）。
- 合并 main 后门禁：`77a9538` 1452 passed / 0 failed / 10 ignored。

## 追加：Wave 11 — 解锁会话上屏测量/四语窗口镜头与 macOS 真窗口鼠标复验（2026-12-21）

Owner 确认会话解锁后派两路：`team/unlocked11`（上屏测量 + i18n 真窗口镜头）与 `team/macos-mouse11`（macOS 真窗口合成鼠标复验 + 修复发现的标题栏双击缩放缺陷）。两路均独立评审、修 P2 后 `--no-ff` 合并；`unlocked11` 合并 `4b6187d`（门禁 1452 passed），`macos-mouse11` 合并 `99b29b1`（门禁 1454 passed / 0 failed / 10 ignored）。

### `team/unlocked11`（issues 22/33/5 解锁测量；分支 HEAD `3014e40`，合并 `4b6187d`）— ACCEPT WITH CHANGES（无 P0/P1，文档数字 P2）→ 修复
- Spike B `live` 60 s 上屏复测（内置 MacBook Air 扬声器，未切换系统默认设备）：r5 干净 60 Hz（3600 帧）lead 8.33 ms measured、mean +8.27 / p95 8.31 / max 8.32 / drift 0.01；r3 干净 30 Hz（1800 帧）lead 16.66 ms、mean +16.50 / p95 16.62 / max 16.65 / drift 0.03；r2/r4 60 Hz 漏刷新（2671/2820 帧，drift 8.36 为漏拍双峰分布）；r1 看门狗 exit 2 保留为证据。README 新节 + `check-spike-tables.py` `spike_b_unlocked11()` 逐格核对。
- Spike A 软解 60 s 上屏 `realtime`（70 s 不循环片源）：h264-1080p30 29.983 fps / CPU 41% / dropped 1/1862；h264-4kp30 30.000 fps / 123% / 0；hevc-4kp30 30.000 fps / 143% / 0；口径如实注明实际刷新回调约 30 Hz、窗口非前台（active 0.03–0.18），未与 spike5 硬件 60 Hz 行并排；`spike_a_soft_live()` 核对。
- issue 33：Settings / MCP / 未保存确认面板四语真窗口 12 张 PNG（`docs/evidence/p2/unlocked11/i18n-panels/`，空项目窗口；zh-Hant 带素材窗口 CoreText 可下载字体阻塞如实记录）；docs/I18N.md 与 issue 33 行更新。
- 评审 P2 修复 `3014e40`：jitter max 0.071–0.089、回调数 12207–12212、issue 22/43/44 状态行同步、README 取数说明（r3 lead 16.66 vs RESULT_ROW 16.67）、`architecture_unlocked11()` 核对 ARCHITECTURE 两张子集表、锁屏复查落盘/措辞/CoreText 采样说明。

### `team/macos-mouse11`（issues 32/38/41/44；分支 HEAD `2925bcc`，合并 `99b29b1`）— ACCEPT WITH CHANGES（无 P0/P1，P2 提交署名/REPORT）→ 修复
- 解锁时 `.cghidEventTap` 合成鼠标可送达 GPUI 真窗口（ToDesk session 级 defaultTap 已不在）：标题栏 5 个 pill、标题栏拖动、未保存面板 Cancel/Discard/Save 鼠标点击、字幕块右键菜单（可见；Delete Caption 生效 + ⌘Z 恢复；点击不穿透）、FontPicker（选 Al Bayan 不带动 Size 滑杆）、12 色色板、字幕文本框点击定位/拖选/Shift 点击/失焦提交、字幕滑杆拖动 + 一步 undo、tooltip（Mute/Solo/Hide/Viewer zoom）、TabStrip “N more tabs” 菜单切换隐藏标签——全部 PASS（56 张真窗口 PNG、tools/ 脚本、日志 `docs/evidence/p2/macos-mouse11/`）。
- 发现并修复缺陷（issue 32 残余）：自绘标题栏双击缩放无效（`title_bar()` 未调用 GPUI 动作）→ 标题栏根 div 响应无修饰键纯双击调用 `Window::titlebar_double_click()`（macOS 按 `AppleActionOnDoubleClick` Zoom/Minimize/None/Fill；其它平台 no-op），标题栏控件仅在纯双击 mouse-down 时 `stop_propagation`（单击/拖动/pill/tab 自身点击不变）；`#[gpui::test]` TestWindow 测试 + 红→绿日志。
- 评审 P2 修复：重建合并提交 `09c2364` 补 `merge:` 前缀与 `Co-Authored-By`；REPORT 头部/§6 限定「初验轮」与最终状态；补红→绿与 tA3 首点说明（`3d28c86`/`2925bcc`）。
- **真窗口复验（2026-12-22 09:18，解锁会话）**：修复后在真窗口复跑 `tools/orchestrate.sh tJ-titlebar-zoom.sh tA-titlebar.sh` rc=0——空白条三处双击缩放 `1470×923` 并恢复、⇧ 双击不缩放、Search pill / tab chip 双击不缩放且自身点击仍生效、拖动正常、tA 5 pill + 拖动回归通过（`docs/evidence/p2/macos-mouse11/postfix/`）。

## 追加：Wave 12 — macOS 真窗口 Wave 6 17 项与链接文件夹流程复验（2026-12-21/22，`team/macos-parity12` → `82a9957`）

解锁会话下用 `.cghidEventTap` 合成鼠标在 macOS 真窗口补完 issue 38/41 的真窗口残余（纯证据/文档，无产品代码改动；独立评审 ACCEPT WITH CHANGES → P2 修复 `1f6991f`）。
- **Wave 6 17/17 PASS**（1200×800 真窗口，18 条断言全部 attempt 1）：轨道头 A1 M / A2 S / V1 眼 / V2 锁、增益药丸 +20px→gainDB 3.0、Exposure 滑块 0.9398、Shadows 色轮 |y| 0.7742、淡入手柄 35/30、增益线 →−26.9 dB、标记单击面板差 11.152 + 拖到 2.0 s、竖向分隔条 252→292、横向分隔条 597→567 且松手不粘滞、`+Video`/`+Audio` 2→3、导出 Vertical 裁剪框 [255 368]→[295 408] 且松手不粘滞；20 张真窗口 PNG + sha256。
- **issue 41 链接文件夹真窗口 11/11 断言 PASS**：F1 Reload Folder from Disk（磁盘加 `new.mp4`、删 `b.mp4` → assets `[a,c,new]` + toast “Folder reloaded from disk”）；F2 缺失文件夹 → 激活 sync 出现缺失 banner/Offline 磁贴/缺失右键菜单无 Reload → banner Locate 自绘对话框输入新路径 → `folders[0].path` 与资产迁到 `moved/broll2`、banner 消失、Online；F2b 顶层缺失右键 Locate → `moved/broll3`；F3 窗口激活 sync 加 `d.mp4`/删 `b.mp4` → assets `[a,c,d]`；20 张 PNG + sha256。
- 首轮锁屏前部分证据（13/17 有效通过 + 一条旧脚本空断言、锁屏时间线、探针推断标注）保留；未发现产品缺陷。残余：切 tab 触发刷新分支、真实 Reload 改名/移动分支、中文输入法路径输入、真人手点。
- 干净 main 门禁 `82a9957`：10/10 exit 0（1454 passed / 0 failed / 10 ignored）。

## 追加：Wave 13 — issue 44/41 低优先小项（无需特殊环境）（2026-12-22，`team/core13` → `f0142cc`、`team/ui13` → `32574d4`）

两路并行完成 issue 44 中不需要特殊环境的后端与 UI 小项；各自独立评审（均 ACCEPT WITH CHANGES → 修复 → ACCEPT），干净 main 门禁 10/10 后推送。

### `team/core13`（后端；分支 HEAD `1b5448e`，合并 `f0142cc`）— ACCEPT WITH CHANGES（无 P0/P1；前缀/README P2）→ 修复
- `editroom-audio::mixer` 导出 `MAX_CLIP_READ_OVERLAP_FRAMES: usize = 2`（推导自 `ensure_raw` 的 lo/hi 公式），`editroom-export` 改为别名引用；新增真实 `StreamMixer`+`ClipDecoders` 测试：140 个 1.1 s AAC 片段、`speed=1.0001` 触发 2 帧重叠并触发 48 MiB LRU 淘汰，断言淘汰发生、`restarts==0`、overlap==2、与无淘汰参考逐位一致；抽出 `stream_tracks`。
- 淘汰测量标签更正为 `near-budget`/`over-budget`（120/140 均会淘汰，历史 memory.log 不改）。
- open-GOP VideoToolbox 解码测试：先逐位比较帧并打印 `pixel-identical`（不再打印虚假 99.0 dB），非 identical 仍算 PSNR 并保留 ≥35 dB 门槛。
- `editroom-render::probe_source_colors_with` + `Editor` `PreviewProbeCache`（键 = revision + ffmpeg 路径 + 探测输入集合）：overlay-only 预览变化复用 HDR 探测，revision/素材/ffmpeg 变化重探；计数测试红→绿。
- `editroom-analysis` `caption_blocks_report`：部分素材转写失败/不可用时 `CaptionFailure`，MCP `get_frame` 在 blocks 非空且有失败时附 `partial transcripts` note（全失败/空仍报 unavailable）；测试覆盖。
- app 合成导出新增 4 s 源 1..3 s `range_only` 真实测试（audio+video、60 帧、约 2.0 s）；`pool_allocations.rs` 补第 3 个测试取锁提示注释。
- 评估后不做：headless/MCP 同步转写调用级总超时（每素材已有 `analysis.whisperTimeoutSecs` 上限；新增全局设置需 Settings 面板属 UI，收益低；保留记录）。
- 评审 P2 修复 `1b5448e`：两提交前缀 `perf`/`style` → `refactor`（只改标题、tree 逐提交一致）、issue 41/44 与 FULL-PARITY 状态同步、REPORT P3 备注；干净树门禁 10/10（1460 passed），合并 main 后门禁 1460 passed。

### `team/ui13`（UI；分支 HEAD `c3bb345`，合并 `32574d4`）— ACCEPT WITH CHANGES（P1 + P2）→ 修复 → 复核新 P2 回归 → 修复 → ACCEPT
- 字幕文本框：`word_range_at`（字母数字/下划线；连续 CJK 一词）/`select_word_at`/`select_line_at`——双击选词、三击选逻辑行；越界拖动 33 ms tick 自动滚动（`DragState::CaptionText { pointer }`，聚焦守卫、失焦清除）；未聚焦点击定位光标（未聚焦顶部窗口 `from_top` 修复 >4 行文本落错行），聚焦点击兜底仅在位移 ≤2 pt（GPUI 拖动阈值）时生效，避免双击后拖动选区被松手点击收缩；`point_in` 守卫防陈旧 bounds；`--script` 原行为不变。
- TabStrip：“N more tabs” 宽度按 `(Lang, hidden)` 缓存（shape 失败不缓存、下帧重试、回退 124）；canvas 实测宽度变化 >0.5 pt 时 `on_next_frame` 立即补一帧（首帧回退与固有 1 帧滞后保留并记录）；弹层下层 hover 评估后不做（GPUI hover 由 hit_test 几何决定，`.occlude()` 会破坏 root 拖动），新增守卫断言无 `occlude/block_mouse_except_scroll`。
- 评审：P1 未聚焦 >4 行落错行 → `from_top` 修复 + 7 行 TestWindow/纯几何/红→绿测试；P2 自动滚动缺聚焦守卫、stale-frame 缺命中守卫、1 帧双击竞态 → 修复；复核发现兜底导致双击后拖动选区收缩 → down/up 位移 >2 pt 忽略并补 TestWindow 回归（`9d6aeef`/`37d1976`）→ ACCEPT。
- 干净树门禁 10/10（1476 passed / 10 ignored），E2E 13 shots PASS；合并 main 后门禁 1476 passed。

## 追加：Wave 14 — issue 26 外部终止走未保存面板（2026-12-22，`team/appquit14` → `53be4fb`）

- 方案（D-020）：`editroom-platform/src/termination.rs` 运行时给 GPUI `GPUIApplicationDelegate` 实际类补 `applicationShouldTerminate:`（`object_getClass` + `class_addMethod`，编码 `Q@:@`；幂等；上游已实现→`UpstreamPresent` 让位；无 delegate→`Unavailable` + stderr 警告）；`TerminationState` 状态机管 self-quit/pending/asking/panic→Cancel。
- app 对接：干净→`NSTerminateNow`（并先打印 `--stats` 一次）；脏→复用既有 `PendingAction::QuitApp`/`plan_exit`/`UnsavedFlow`/`SaveAsFlow` 未保存面板 + `NSTerminateLater`；Cancel/Escape/流程被替换→`replyToApplicationShouldTerminate:NO`（render 安全网 + `switch_tab`/`remove_tab_at`/`request_exit_core` 相关路径 reconcile；退出流程内部切标签走 `switch_tab_core` 不误取消延迟答复）；Save/Discard 批准→`print_stats_and_shutdown` 后下一拍回 YES；`quit_app` 一次性 allow 标志避免二次询问。无新依赖/设置/环境变量，app 保持 `forbid(unsafe_code)`。
- 真窗口（16:52:58–16:53:54 解锁，二进制 `388a8de3…`）`tools/run.sh` **7/7 PASS**：T1 干净外部终止（`--stats` 恰 1 行、无面板、rc 0）；T2 脏外部终止保持 + 面板出现（中心 59.29→48.84、203,054 px）；T2a 鼠标 Cancel 留窗截图逐字节相同；T2b ⌘D Discard rc 0 文件 sha 不变；T3 Enter Save 写盘（assets 1→2、clips 2→4）rc 0；T4/T4b ⌘Q 回归、T5 红按钮、T6 Quit 菜单全 PASS；13 张截图本轮新拍（`shot()` 先删旧图、失败即判红）。
- 评审：ACCEPT WITH CHANGES（无 P0/P1；测试计数/时间/stats/reconcile 路径/脚本路径 P2；复核证据 P1：T6 曾用旧图误判→截图新鲜度强制 + 16:52 重跑）→ `9fc659d`/`15c17e2` → ACCEPT。
- 未验证/限制：字面 Dock 右键 Quit/注销/关机（同一 AppleEvent 路径 `NSRunningApplication.terminate()` 已验证）；未命名工程 Save As 外终止与多标签逐个 Save 仅路径/单测；最小化/遮挡时面板不可见且 AppKit 保持 Later 等窗口恢复；仅单 Workspace 假设；x86_64/Linux/Windows 未实机。
- 干净 main 门禁 `53be4fb`：10/10 exit 0（1493 passed / 0 failed / 10 ignored）。

## 追加：Wave 15 — 三平台自包含发布包准备 + 门禁测试 flake 根治（2026-12-22）

Owner 要求用户无感知的三平台产品包（macOS/Linux/Windows 自包含、不依赖用户安装 FFmpeg）。三路打包 + 一路 flake 修复，各自独立评审、P1/P2 修复后 ACCEPT，合并后干净 main 门禁 10/10（1493 passed / 0 failed / 10 ignored）。

### `team/release-windows15`（Windows；分支 HEAD `0a648aa`，合并 `e07a704`）— ACCEPT WITH CHANGES → ACCEPT
- `scripts/package-windows.ps1`：缺 FFMPEG_DIR/必需 DLL/CLI/许可文本即 fail-closed；强制含 avfilter+avdevice 并复制全部 bin DLL；CLI 配置与可执行性检查、拒 GPL/nonfree 与 GPL DLL 名、要求 `--enable-libopenh264`；生成 `FFmpeg-NOTICE.txt`、`AppIcon-LICENSE.txt`、`MANIFEST-SHA256.csv`、zip 哈希；松散 `.ico` 仅作快捷方式（exe 图标来自原生构建 `build.rs` embed-resource）。
- 补根 MIT `LICENSE`（与 Cargo.toml 一致）、`docs/WINDOWS-VALIDATION.md` 实机验证清单（构建/负向夹具/干净机器/manifest/Dependencies/图标/导入导出模板）。**无 Windows 机器**，全部实机项未验证（文档明确标注）。

### `team/release-macos15`（macOS；分支 HEAD `9e6c71c`，合并 `659186e`）— ACCEPT WITH CHANGES → ACCEPT
- `scripts/build-ffmpeg-lgpl.sh`：固定 FFmpeg 8.1.4 + OpenH264 2.7.0 源码与 SHA-256，`--disable-gpl --disable-nonfree --disable-version3`，共享库 + OpenH264 + VideoToolbox/AudioToolbox，统一 `MACOSX_DEPLOYMENT_TARGET=13.0`（11/11 Mach-O minos=13.0 断言）。
- `scripts/package-macos.sh`：强制 LGPL `--ffmpeg-prefix`；库/CLI 全部打入 `.app` 并改 `@rpath`（无 Homebrew/GPL/外部前缀依赖）；附 LGPL/FFmpeg/OpenH264/图标/项目 MIT 许可与源码说明；全部组件 hardened runtime + secure timestamp 签名（Developer ID），参数解析/文件操作 fail-closed + `--selftest`。
- 验证：DMG 25,138,687 B（sha `c73c4b10…fc210c`）`hdiutil verify` VALID、`codesign --verify --deep --strict` rc 0、`spctl` 如实 Unnotarized Developer ID（**未公证**）、`env -i` 隔离导入/append/导出 stdout 0、包内 OpenH264 与 VideoToolbox 编码成功、解锁会话真窗口解码截图；`docs/decisions.md` D-021、issue 45。未在无 Homebrew 实体 Mac/x86_64 验证。

### `team/release-linux15`（Linux；分支 HEAD `d491442`，合并 `90e6860`）— ACCEPT WITH CHANGES → ACCEPT
- colima Ubuntu 24.04 arm64 重现构建：自建 LGPL FFmpeg 8.1.4 共享库与 CLI（含 OpenH264）；`package-linux.sh` 按受信基础 soname 白名单（含 libmvec）递归收全 App/CLI 的共享库闭包、统一 FFmpeg 运行前缀、GPL 守卫 fail-closed（CLI 与 App 侧配置/内嵌标记 + 禁用库名黑名单）；包内 `usr/share/licenses/editroom/` 8 份许可/源码说明（fail-closed 校验）；仅对暂存副本 `strip --strip-debug`（app 314,366,120 → 54,743,160 B，tar 34,272,979 B sha `f40bfa4e…3084`）；`patchelf` RUNPATH `$ORIGIN` 使 CLI 与所有库脱离 AppRun 可解析；manifest 与 usr/lib 集合严格一致；图标/.desktop 与源 AppIcon 逐字节一致。
- 无网络干净 `ubuntu:24.04`（无系统 ffmpeg/openh264）11 步全 exit 0：AppRun 无头导出 stdout 0、强制 App→包内 `libopenh264` 重编码 1920×1080 2.0 s、包内 ffprobe/buildconf；Xvfb 窗口非空白、`_NET_WM_ICON` 65,538 项像素与 256px 源图一致。AppImage 未产出（无固定版本 appimagetool）；glibc 2.39 基线；x86_64/老发行版/实体机未验。Linux release 7 条 dead_code 警告记 issue 46。

### `team/captions-wait15`（主门禁 flake；分支 HEAD `accbd7c`，合并 `81533f4`）— ACCEPT
- 合并 release-macos15 后干净 main 门禁一次失败：`offline_caption_asset_is_picked_up_when_its_file_appears` 用固定 2000 次 `refresh+yield_now`（实测约 984 µs）等待 caption worker，`-j 8` 并行负载下 worker 未调度完即退出循环，断言拿到 `Listening{0,1}`。生产状态机无问题；注入 50 ms 延迟确定性复现 3/3 失败。
- 改为 10 s Instant deadline + 2 ms 轮询，循环后断言 `!job_running` 并保留 `Unavailable` 断言；注入延迟 10/10、20 路 CPU 压测 300/300、workspace ×2 1493 passed、干净树门禁 10/10。仅测试改动。

### 最终状态
- main `90e6860` 干净树门禁 10/10，1493 passed / 0 failed / 10 ignored；三平台包与未验证/发布前事项见 issue 45–47。macOS 公证（上传 Apple）待 Owner 确认；Windows 实机与其它发布前合规项待环境/人工。

## 追加：Wave 16 — macOS 公证、发布文档/第三方声明、Linux AppImage 与随包版权全文（2026-12-22）

Owner 指示「继续推进」后三路并行（notarize16 / release-docs16 / linux-polish16），各自独立评审、P1/P2 修复后 ACCEPT；最终干净 main `c7dc6e2` 门禁 10/10（1493 passed / 0 failed / 10 ignored）。

### `team/notarize16`（macOS 公证；分支 HEAD `3b4b162`，合并 `c74a961`）— ACCEPT WITH CHANGES → ACCEPT
- 新增 `scripts/notarize-macos.sh`（显式调用才上传；凭据三文件或 `NOTARY_*_FILE`、可选 `--keychain-profile`；日志脱敏；`--preflight`/`--selftest`；流程：签 DMG → 提交 1 → staple DMG+app → 用 stapled app 重建签名 DMG → 提交 2 → staple 最终 DMG → validate/spctl/codesign/hdiutil）；修复 umask 导致 DMG 内 app 权限 700/600 → 755/644。`package-macos.sh` 默认流程不变。
- 结果：提交 `37c8196e…`、`3b46418d…` 均 **Accepted**（本轮 8 次全部 Accepted）；`stapler validate` app/DMG rc 0；`spctl -t exec Editroom.app` **accepted, Notarized Developer ID**；DMG `spctl -t open` accepted；`codesign --verify --deep --strict`/`hdiutil verify` rc 0；DMG 拷出 app 隔离导出 rc 0 stdout 0。最终 DMG 25,151,708 B sha `4ed63b85…8158`（外盘 `notarize16-fddc15bc/dist/`）。
- 评审 P2 修复 `3b4b162`：REPORT 权限文件名/失败行为措辞、记录 notarytool argv 对同用户 `ps` 可见的残余风险（可选 keychain profile 路线）、PLATFORM/FULL-PARITY 历史「未公证」表述与当前状态同步。D-022、issue 45/47。
- 未验证：第二台干净 Mac 的 quarantine 断网双击、macOS 13 真机、x86_64、最终 app 真窗口 GUI 重拍（代码未变）、票据绑定构建字节。

### `team/release-docs16`（发布文档；分支 HEAD `dd4d520`，合并 `730873c`）— ACCEPT WITH CHANGES → ACCEPT
- `CHANGELOG.md`（0.1.0，注明未公开发布，功能域摘要与已知限制）、`docs/RELEASE.md`（版本/gates/三平台打包/哈希/许可/Owner 确认 tag 发布清单）、README 用户安装/运行与「功能对照见 FULL-PARITY（含降级/未移植）」措辞。
- `scripts/gen-third-party-notices.py`（stdlib 离线、`cargo metadata --locked --offline`、确定性、`--check` 漂移检测、`license_file` 相对化 + 本地路径前缀拒绝）+ `docs/THIRD-PARTY-RUST.md`：728 个 crates.io 第三方包、0 NOASSERTION、Source 列；含 MPL/LGPL/GPL-option 条款包列出。
- 评审 P1/P2 修复 `dd4d520`：README 删除不可直接运行的 `usr/bin/editroom-app` 指引、RELEASE Linux 哈希来源/版本重生成/`demo-media` 措辞、CHANGELOG MCP 345、生成脚本路径消毒/Source 列。

### `team/linux-polish16`（Linux AppImage + 版权全文；分支 HEAD `2f7e905`，合并 `c7dc6e2`）— ACCEPT WITH CHANGES → ACCEPT
- `package-linux.sh`：可选 AppImage 输出（固定 AppImageKit `continuous` asset + 写死 sha256 `a48972e5…574d`；指定/找到工具时 `APPIMAGETOOL_SHA256` 必需，未设/非 hex/不匹配/工具失败/ELF/大小/sha 异常均 fail-closed 并删半成品）；release-12 因 runtime 需未版本化 `libz.so` 被弃用并有失败日志；AppDir 增加 `third-party/`（23 个随包库 = 15 个 Ubuntu 包 copyright 全文 + 7 个 FFmpeg 库指向既有许可，fail-closed dpkg 映射 + INDEX 精确覆盖）。
- 产物：AppImage 34,775,424 B sha `c7d9ce0c…a1fa0ee`；tar.gz 34,293,163 B sha `a6f10bd0…97acac`（81 条，42 条许可相关）。干净无网络 ubuntu:24.04 容器：`--appimage-extract-and-run` 与 `APPIMAGE_EXTRACT_AND_RUN=1` 导出 exit 0/stdout 0，解包 AppRun exit 0，许可完整；FUSE 直接运行未验证（容器无 `/dev/fuse`）。
- 评审 P2 修复 `2f7e905`：PLATFORM 状态矩阵更新、SHA 必需校验（假工具 11 条负向测试）、空值守卫、verify rc 落盘/权限、release12 命令+exit 127 日志、shellcheck 清零；合 main `c74a961` 解 PLATFORM/issue 47 冲突（保留 macOS 已公证 + 文档 + Linux AppImage/许可全部完成项）。
- 未验证：FUSE 直接运行/真实桌面双击、极简系统 `libz.so.1`、实体机/其它发行版/x86_64/Wayland、Linux 全量 workspace 门禁、OpenH264 专利与法务审核。

### 最终状态
- 干净 main `c7dc6e2`：10/10 exit 0，1493 passed / 0 failed / 10 ignored；issue 47 剩余：实体干净机/架构验证（macOS 无 Homebrew 实体机/13/x86_64；Linux 实体机/x86_64/Wayland/FUSE；Windows 全量实机）、OpenH264 专利与最终法务审核、正式发布动作（版本确认/tag/对外发布，Owner 确认）。
