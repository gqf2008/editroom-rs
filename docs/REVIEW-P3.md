# Wave 3 独立评审记录（完整复刻收尾）

> 评审纪律：作者不自评；每路由独立评审代理（非作者）只读评审，结论 `ACCEPT` / `ACCEPT WITH CHANGES` / `REJECT`；
> P0/P1 必须修复或给出书面处置；修复后由原评审者复核 delta。评审工作稿存
> `/Volumes/DataExt/tmp/review-wave3-<route>.md`（-r2 为复核），本文件为入库结论与处置记录。

## 总览

| 路 | 分支 | 评审结论 | 修复后复核 | 合并提交 |
| --- | --- | --- | --- | --- |
| D 真实模型分析 | `team/analysis3d` | ACCEPT WITH CHANGES（P1×2） | ACCEPT（+1 低危格式回归小修） | `6de223e` |
| B 渲染缺口 | `team/render3b` | ACCEPT WITH CHANGES（P1×4） | ACCEPT | `3abc2fa` |
| C MCP 与导出 | `team/mcp3c` | ACCEPT WITH CHANGES（P1×2） | ACCEPT（+3 nit 收尾） | `53f7037` |
| A 界面与编辑器 | `team/ui3a` | ACCEPT WITH CHANGES（P1×2） | ACCEPT | `d009251` |
| E 平台与真上屏 | `team/platform3e` | ACCEPT WITH CHANGES（P1×1） | ACCEPT WITH CHANGES（余 3 P2 小修，无 P0/P1）→ 修复后合并 | `72150a4` |

门禁：D+B+C+A 合并后干净 main `8e4c5fb` 复跑 `scripts/gates.sh` 10/10 exit 0（GATES GREEN）；E 合并后再复跑见 `docs/evidence/p2/wave3-final-gates/summary.txt`。

## D — 真实模型分析（合并 `6de223e`，分支 HEAD `1022285`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**。

已核对通过：`analysis.*` 行为开关只来自 `editroom-settings` 且热加载，无新增 env 开关；抽音频复用 `editroom_media::probe/decode_audio`，work dir 私有且 Drop 清理；WER 0.0444/0.0222、zh CER 0.0000 与原始日志逐项一致；证据目录 432 KiB 无模型/大二进制；`api-snapshot`/`dup-ledger`/fmt 干净。

- **P1-1（已修复）**：真实 whisper.cpp 中文输出把 ASCII 标点（`,`）作为独立 token，导致 `Transcript::text()` 出现 `很好 , 我们` 空格、纯标点 Word、跨标点短语搜索失败。修复：`words_from_token_values` 纯标点 token 并入前一词（含 `words.last_mut()` 扩展）；`join_words`/`word_units` 对 CJK+ASCII 标点不加空格；缓存版本升 `whisper-cli/v3`；补真实 token 序列回归测试。
- **P1-2（已修复）**：REPORT 引用的 `bench-script.log` 未入库、`rc=0` 与降级场景 `exit 0` 无原始凭据。修复：重跑 `scripts/analysis-real-bench.sh` 并把完整 stdout（含 10 条 `REAL_MODELS … exit=0`、3 条 `DIRECT … exit=0`、末尾 `analysis-real-bench exit=0`）提交为 `docs/evidence/p2/wave3-analysis/bench-script.log`；4 图 CLIP 手测数字换成脚本日志。
- **P2（已修复）**：tagger 脚本 ffprobe 失败/有视频流 0 帧非零退出（+3 夹具测试）；抽音频 4h 上限与 24h 残留清扫；whisper/tagger 占位符名单按 provider 拆分；tagger 缓存键纳入脚本/模型身份；注释归位；报告/文档口径收窄（App 搜索索引缓存、legacy `EDITROOM_*` 路径回退、CER 只计字母数字、settings 证据路径说明）。
- **复核补充（已修复）**：`join_words` 把 `Hello. (world)` 粘成 `Hello.(world)` 的格式回归；`word_units` 中间空位标点注释与实现不一致；`clip_tagger` 测试在无 `python3` 环境跳过。
- **未验证/限制（如实保留）**：仅 whisper.cpp flavor 实跑；仅 base.en/small 两模型、单次运行 cold 波动 ±30–50%；CLIP 固定 38 标签、非校准、未做准确率评估、`taggerUrl` 未实跑；App 搜索面板 tagger 仍硬编码 unavailable；长音频/超长视频未压测；无模型时 `available` 为静态检查、调用层报 `Failed` 且搜索不标 degraded。

## B — 渲染缺口（合并 `3abc2fa`，分支 HEAD `97e97a4`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**。

已核对通过：`swash`/`unicode-bidi` 已固定版本（MIT/Apache-2.0）、无新依赖；无 env 行为开关；证据 PNG ≤ 42 KB、无大文件；HEVC alpha 经 `hevc_videotoolbox -pix_fmt ayuv` 实测 `yuva420p` 真 alpha（中心 alpha 0.498、合成 0.498/0/0.502），`hevc_alpha_capability` 改 `Unknown` 与消费方同步；HLG/PQ 逆曲线/矩阵/roll-off 数学自洽；cover 画布几何与 `editroom_export::Reframe` 一致。

- **P1-1（已修复）**：预览每帧重建 `ReverseStore`（完整前向解码 + 反复写删外盘 spill）。修复：`ReverseBufferConfig::disabled()` 并在 `editroom-editor/preview.rs`、`editroom-app/preview_worker.rs` 预览路径关闭预取；测试断言禁用不建 store/不写 spill/无 note。
- **P1-2（已修复）**：`ReverseStore::frame_at` 窗外时间戳夹到边界帧、fallback 不触发（>1s 转场 lead-in 错帧）。修复：窗外返回 `None` 触发 `media.rs` 惰性 fallback 解码；补窗外与 1.5 s 窗外逐字节一致测试。
- **P1-3（已修复）**：`probe_source_colors` 无条件覆盖显式 `other.sourceColor`。修复：`RenderLayer::source_color: Option<SourceColor>`，`probe_source_colors` 只填 `None`；显式 HLG/Apple Log 在 SDR 探测后保留；消费方/示例/快照同步。
- **P1-4（已修复）**：app 预览每帧每素材 spawn ffprobe + 每帧重烘 33³ cube。修复：`SourceColor::bake` 进程级缓存；`preview_worker` 按 revision 缓存 compositor/探测/notes，stderr 仅在 note 集合变化时输出；补缓存复用测试。
- **P2（已修复）**：spill 错误路径 RAII 清理；`build` 校验 spill_dir 外盘；零长度窗口只在首帧后停止；显式 `other.sourceColor` 未知拼写宽容回退；editor `PreviewCache` 保留 probe notes；`Reframe::crops` 阈值统一 0.001 并加跨 crate 一致性测试；README 倍率算术改正（470.3 vs 67.4+27.9 ≈ 4.9×）；示例 FFmpeg 版本实读；HDR 黑位门控注释/报告说明；app 导出叠加层注释改事实并记 issue 7；spill 测试不再静默跳过；报告如实写「全部 HEVC 与 alpha 层走旧路径」。
- **未验证/限制**：Indic/Thai 未测试，脚本分段按首个非 Common 脚本；TTC face 0；字体回退字符级；reframe 导出面板无裁剪中心（issue 7）；Reverser 基准单夹具、spill 目录探测 macOS 取向；HEVC alpha 仅 macOS FFmpeg 8.1；HDR 为原版 macOS 拟合近似、HDR 工程输出不支持；Apple Log 明确不支持（ffprobe 8.1 无 log side data，记录 note 并直通）；反转 HEVC/alpha 走逐帧旧路径。

## C — MCP 与导出（合并 `53f7037`，分支 HEAD `70f1b11`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**。

已核对通过：13 新工具 + 7 受限项全部有真实实现与分发，无整工具 unsupported；`url` 精确 `=2.5.9`、`libc` 沿用 workspace 既有依赖，`Cargo.lock` 未新增 crate；`Sources.txt`/路径/`export` 目标守卫；stdout 只协议；无凭据入库；长工程数字与 `raw.log` 逐项一致（video 1h 3 轨 +1.2 MiB/1.88 s；音频 PCM 线性增长，1h 双轨外推 ~7.8 GiB，如实写风险）；`mcp-smoke` 336 checks 复现一致。

- **P1-1（已修复）**：`download_media` 自动重定向可被 302 绕过 https/loopback 门控（SSRF + 明文降级）。修复：`redirects(0)` 手动 ≤5 跳，每跳校验仅 https 或 loopback http，https 目标为 loopback/私有/链路本地/ULA/组播/未指定/文档地址（含 IPv4-mapped）或 DNS 解析到这些地址一律拒绝；补 302 负向、私有 https、重定向环、地址族单测与回环冒烟。残留：DNS 重绑定窗口已文档写明。
- **P1-2（裁决并修复）**：`mcp.allowDownload` 可被 MCP 客户端用 `set_setting` 自行打开，默认关不是真闸门。**Leader 裁决**：把 `mcp.allowDownload` 从 MCP 侧 `WRITABLE_KEYS` 移除——只能由应用设置文件/Settings 面板改；`mcp.port` 保留可写。`get_settings` 回显 `writable:false`；冒烟改为直接写隔离设置文件验证 off→on→off 热加载并断言 `set_setting` 拒绝。
- **P2（已修复）**：`Sources.txt` 拒符号链接（`symlink_metadata` + Unix `O_NOFOLLOW`）、字段清洗、导入成功后写入且失败回滚；IPv6 `[::1]:port` 用 `url::Url` 解析 + IPv6 回环冒烟；`search_media` shows 补路径与缓转转写匹配；`format:"audio"` 拒绝 `wait:false` 并标 `synchronous/timeout_applied:false`；`settings.not_applied` 回显未生效项；`export name` 清洗 `\` 并断言父目录；`set_captions` 语义与描述统一；文档/描述/计数修正；`is_blocked_remote` 补 CGNAT `100.64.0.0/10` 与 `0.0.0.0/8`。
- **未验证/限制**：真实外网 https 下载未实测（仅回环）；DNS 重绑定；Windows `Sources.txt` 无 `O_NOFOLLOW` 等价物（TOCTOU 窗口，未在 Windows 实测）；`export` 仅 H.264 编码器（HEVC 明确拒绝，不链接 GPL）；`quality` 不生效；`format:"audio"` 仅同步；`set_captions edit` 需缓存 transcript；1h 多轨音频导出未实跑（外推 ~7.8 GiB 风险）；视频长工程基准为 64×36@1fps 缩放夹具；`mcp.port` 为唯一 MCP 可写键。

## A — 界面与编辑器（合并 `d009251`，分支 HEAD `fa18039`）

评审结论：**ACCEPT WITH CHANGES → ACCEPT**。

已核对通过：Owner 铁律——Settings 面板遍历 `keys::all()` 全部 25 键、bool/string/number 写回 `Settings::set`（原子写）、`stamp()` 热加载、工具栏开关读写设置文件、无新增 env 行为开关、凭据仅存在性检查不保留/不显示/不写；检查器每个动作走一个公开 `Editor` setter、一步撤销、值域一致；`.cube` 走 `editroom_render::CubeLut`（1D/3D、大小上限）、导出像素 diff 73.378/255 改 265225/409920 像素；scrub 复用 `editroom-audio::scrub`+`timeline_map`+cpal，无设备优雅降级只记一次 stderr；Magic Check 只对本地端点 TCP 探测、不联系远端；E2E 206 步可复现、8 张截图、stdout 0 字节；合并 main 保留 B/C 意图。

- **P1-1（已修复）**：保存中关闭标签可丢保存期间的新编辑；`save_as_after` 全局单槽不绑定来源标签。修复：`TabBinding { tab_id, generation }`，`take_after_save/take_for_recovery` 仅匹配绑定释放，`switch_tab/close_active_tab` 取消续作；Saved 经 `resume_after_save` 重查 dirty（变脏即重新弹 Save/Discard/Cancel）；补单测。
- **P1-2（已修复）**：切换标签不暂停离场 backend（后台音频、双播放器）。修复：`Backend::pause`；`switch_tab`/`close_active_tab` 对离场与恢复 backend 调 `suspend_backend`（pause + stop_scrub）；补单测。
- **P2（已修复）**：Settings 卡片溢出/重复 Close；Magic 行与摘要截断溢出；audio 剪辑不再显示 GEOMETRY（`is_transformable()`）；LUT 错误/路径陈旧清理；`magic.*` 变化清 `provider_check`；magic-check 移出 UI 线程、遍历全部解析地址（300 ms/地址、1.2 s 预算）；scrub 解码 40 ms 节流 + 开关关闭时关流；`SETTINGS.md` 三处纠正与「未验证」小节；`scripts/e2e-p2.sh` 隔离 `EDITROOM_SETTINGS_PATH`；E2E 206 步从干净 HEAD 重跑（HEAD=f67e3c6、uncommitted 0）；04/05 截图滚动到 GEOMETRY/LUT 区；补 inspector/tab/provider/slider 单测；修重复 `"status"` key、范围校验（`mcp.port` 1..=65535、`magic.timeoutSeconds` 1..=600、`whisperTimeoutSecs` (0,86400]、`app.theme` 枚举）。
- **后续小项（记 issue 8）**：scrub cpal error 回调可能刷 stderr（建议只记一次/限频）；`SetLut` 接受无 `.cube` 后缀路径与 inspector 仅识别 `*.cube` 不一致；`TextSize` 滑块 12..600 与编辑器范围 1..4096 的显示上限；`SETTINGS.md` 的 MCP 描述被合并压缩可恢复细节。
- **未验证/限制**：真窗口截屏未做（全是离屏 `render_to_image`；路由 E 也因锁屏未取到）；audio scrubbing 只验证输出流打开，未耳听验证；theme 切换未实现（值可读写+范围校验）；scrub 解码仍在 UI 线程（40 ms 节流）；magic-check worker 线程分离不 join；UI 点击接线经脚本动词驱动而非合成鼠标点击。

## E — 平台与真上屏（合并 `72150a4`，分支 HEAD `3c6207f`）

评审结论：**ACCEPT WITH CHANGES → 修复后无 P0/P1，3 个小 P2 修完合并**。

已核对通过：`tags.rs` `kill -KILL -- -<pid>` 在 procps 与 BSD kill 都正确；`editroom-app` 3 处非 macOS `let _ = window` 不改 macOS 行为；`linux-colima.sh` 只用外盘、不碰 172、不装宿主包；FFmpeg 产品链接 LGPL-only（`--disable-gpl --disable-nonfree --disable-version3`、gpl libs 0）；证据数字与日志一致（run14：fetch 0/fmt 0/build 0 142s/test 101: 998 passed 2 failed 112s/clippy 0/clippy-evidence 0/gen-media 0/smoke 4 124s）；ext4 重跑日志与测试二进制 hash 吻合；Xvfb 截图实看为完整 UI 非空白；Windows 交叉检查口径克制（NOT verified on Windows）；锁屏探测真实（全黑 Y=16）未伪造；已脱敏用户名/UUID。

- **P1-1（已修复）**：`linux-colima.sh` 门禁缺行/提前结束仍 exit 0（假绿）。修复：`verify_gate_results` 断言 8 门禁（cargo-fetch/fmt/build/test/clippy/clippy-evidence/gen-media/smoke）各恰一行且 rc=0、无畸形/未知行、summary 含 `=== end ===`；`--selftest` 11 夹具；实测 run14 正确判红（exit 1）。
- **P2（已修复）**：ext4 重跑日志 `linux-colima-test-ext4.log` 入库（HEAD d45cf94，1 passed）；脚本增加 `clippy-evidence` 门禁并更正报告「1 处 clippy 红 + 2 处 evidence 静态发现」；profile 缺失以 `colima start --cpu 4 --memory 6 --disk 40` 创建且 `COLIMA_HOME` 不存在时允许创建（外盘守卫 `pwd -P`）；路径守卫拒绝 `..` 并规范化；`kill_process_group_args` 纯函数 + 单测 + 注释；FFmpeg tarball 预期 SHA-256 校验（`8155bdaf…`）；Xvfb 抓图脚本化（`scripts/linux-xvfb-capture.sh`，verdict 要求 `window_found=1` 且非空白）、host 行/HEAD 修正；补写前检索/复用结论；`rustup_install` 不再写入 rc.txt、xvfb 回退行用 `printf` 制表符；`FULL-PARITY` 旧数字 918/919 更新。
- **额外跨平台修复**：Linux 发现 B 路 `latin_shaping_applies_kerning_and_fi_ligature` 混用 swash 与 ab_glyph 行高口径（DejaVu 0.859× em），改为同 `shape_line` 口径（`"A"+"V"` vs `"AV"`）；host 与 Linux 容器 `editroom-render --lib` 156/156（`linux-render-kerning-fix.log`）。
- **未验证/限制**：Linux 全量合并后未重跑整轮 8 门禁（999/1000 为 run14 998/1000 + kerning 修复后的推算；剩余 1 项为 virtiofs 大小写不敏感挂载属性，ext4 单测通过）；`scripts/smoke.sh` 在 Linux 仍失败（GPUI 0.3.0 Linux 未实现 `render_to_image`，exit 4；窗口实际打开渲染由 Xvfb 截图证明）；`package-linux.sh`/AppImage、Wayland、Xvfb E2E 未跑；Windows 未实机验证（`spikes/a-video-to-gpui` 的 `libc::rusage`、`locate_ffmpeg` 无 `.exe`、`$HOME` 路径、非 Unix `kill_process_group` 空操作等静态发现）；真窗口上屏截屏/present 帧率/可听设备时钟音画同步仍被锁屏阻塞（21:36 复测全黑记录在 `onscreen-probe-locked.{log,jpg}`），`onscreen-capture.sh` 未运行；`linux-xvfb-capture.log` 取自非干净树（HEAD d45cf94、uncommitted 4）；ubuntu:24.04 与 rustup 脚本未钉摘要；验证容器用 GPL 测试 CLI 生成片源（产品二进制链接 LGPL-only）。

## Leader 决策留痕（Wave 3）

1. **`mcp.allowDownload` 不可由 MCP 自开**（C 路 P1-2）：从 `editroom-mcp` 的 `WRITABLE_KEYS` 移除，`set_setting` 拒绝；只允许设置文件/Settings 面板改（文件式、热加载、界面可见）。理由：默认关的下载闸门不能由被 prompt-injection 的 MCP 客户端自行打开。
2. **模型权重/工具全部外盘**：whisper.cpp（`/Volumes/DataExt/tmp/tools/whisper.cpp` 94M）、whisper 模型（`/Volumes/DataExt/tmp/models/whisper` 606M）、CLIP ONNX（`/Volumes/DataExt/tmp/models/clip` 150M，Xenova/clip-vit-base-patch32 量化，MIT）、venv（`/Volumes/DataExt/tmp/analysis-bench` ~170M）——不入库；`analysis.*` 设置指向，无 env 行为开关。
3. **HEVC alpha 能力改 `Unknown`**：FFmpeg 8.1 `-decoders` 无 alpha 列但 `ayuv` 编出的流能解出 `yuva420p` 真 alpha；保留 `Unsupported` 给无解码器/未来明确否定。**Apple Log 明确不支持**（ffprobe 8.1 报 bt709/bt2020 无 log side data，不猜测转换，记录 note 直通）。
4. **倒放预取缓冲只在导出/整段播放路径启用**，预览路径禁用（避免每帧重建/写删 spill）；全部 HEVC 与 alpha 层走旧逐帧路径（`VideoDecoder` 无法验证 alpha）。
5. **colima VM/构建数据保留在外盘**（`/Volumes/DataExt/tmp/colima` 10G + `/Volumes/DataExt/tmp/editroom-linux` 16G，已 stop）：便于后续增量重跑 Linux；内盘未落大产物。契约外残留风险见各报告。
6. **真上屏未取证不伪造**：锁屏时 `screencapture` 全黑，证据如实记录阻塞并保留重跑命令；需解锁 + Screen Recording 权限后重跑 `scripts/onscreen-capture.sh` 与 present/音画同步测量。

## 合并后最终门禁

见 `docs/FULL-PARITY.md` §12 与 `docs/evidence/p2/wave3-final-gates/summary.txt`（干净 main 复跑 `scripts/gates.sh` 10 项全 0）。

## 追加：真上屏测量（issue 10，`team/onscreen4` → `c898964`，分支 HEAD `8be8887`）

评审结论：**ACCEPT WITH CHANGES → 7 条 P2 文档/证据项修复后合并**（无 P0/P1）。

已核对：6 张截图均为 2940×1846 真实 `screencapture -l` 上屏窗口图（非 `--demo`、非离屏），YAVG 与 `shots-verify.log` sha256 逐张一致；`scripts/onscreen-capture.sh` 选窗改为「on-screen layer-0 且面积最大」，magic prompt 改 `0:05 Intro` 避开既有 marker；01:05 异常轮（01 显示 41:08 黑预览、03 无 Export 面板，原因未定位）两张 PNG 入库 `logs/abnormal-run3/` 并记 issue 12；Spike A 28 行 RESULT_ROW 无 exit 2，live 10 行 `window_active_ratio=1.0`、`refresh_hz=60.0`、realtime 30.0 fps、max 1080p 60.0 / 4K 58.4–58.5、upload 60.0（数字与日志逐项一致）；Spike B live 60 s：3600 帧、11833 callbacks、mean +4.02 ms ≈ `--lead-ms` 4.167 ms、drift −0.12 ms；默认输出 ToDesk Virtual Audio（48 kHz/2ch/F32/256 帧/5.33 ms），未改系统设置、内建扬声器路径未实跑、绝对物理校准（issue 3）仍阻塞；`logs/session.log` 测量前后 unlocked；`git diff --check` 干净。

P2 修复：播放头时间码换算（6.40 s / 7.57 s）；`received=423` 口径（含 2 s 预热，窗口内 shown=360/dropped=2）；异常轮可复核物 + issue 12；复现命令对齐 `EDITROOM_APP`/target；CGWindow bounds 与 `screencapture -o` 约 1 pt 差异注记；`env.log` 状态行；旧 `wave3-platform/REPORT.md` 两处加 2026-12-19 更正指向（1000×1000 为 GPUI 辅助窗而非权限占位；默认输出 ToDesk Virtual Audio）。

结论：FULL-PARITY §9 真上屏截图与 present 帧率转 `[x]`；音画同步保持 `[~]`（设备时钟 live 数字已入库，内建可听扬声器与绝对校准未做，issue 10 标「基本完成」）。

## 追加：门禁随机失败的修复（`fix/test-flakes` → `72fdb0a`，分支 HEAD `79f0e51`）

评审结论：**ACCEPT**（无 P0/P1；10 条 P2，文档类已在 main 上更正，其余记 issue 14）。

背景：Owner 授权推送后，Leader 在 `main` `8801d6f`（仅文档变更）跑全量门禁，test 门禁 76 passed / 1 failed；代码与此前全绿的提交相同。循环 `editroom-app` 单测二进制可稳定复现随机失败。

- **根因 1（已确认）**：`preview_worker::tests::compose_reuses_the_cached_render_…` 读进程级 `static CACHED_RENDER_BUILDS` 的差值；别的测试经 `refresh()` 起的 `editroom-preview-compose` 线程并发 `compose` 也累加同一计数（诊断二进制直接看到多出的 +1 落在该线程）。修前 app 二进制 ×100 失败 14 次（Leader 复现 8/100）。
- **根因 2（原假设被推翻，触发源未定位）**：`wave1::tests::run_provider_check_validates_configuration_and_probes_local_endpoints` 依赖「刚释放的临时端口现在连不上」。门禁里出现过一次 `reachable in 0 ms`；成员实测本机 macOS 的 `bind(0)` 是顺序分配，并行测试拿不到刚释放的端口，那次失败的真实触发源未定位（候选：别的进程显式绑定，或拦截型代理对 loopback connect 代答）。旧写法依赖内核未承诺的行为，仍然要改。
- **修复（只动 `#[cfg(test)]`，生产行为零改动）**：计数器改 thread-local；closed 端点改用临时端口范围之下（1024–31023）、先 bind 验证空闲的端口，两次调用的候选集互不相交；断言只增强（错误必须含 `connectivity error` 与 closed 地址）。
- **验证**：`scripts/test-flake-hunt.sh` 循环测试二进制并统计失败（退出码为唯一权威）。修后 app ×300、51 个二进制 ×50 均 0 失败；评审者从入库提交重建二进制再跑 ×100 为 0 失败（代码段与证据二进制相同）。
- **如实记录**：此前几次「门禁全绿」含有运气成分（该测试每次整二进制运行约 8–14% 失败）；成员在普查运行中改写脚本导致一轮误报 exit 2（是误报失败而非误报通过），已重跑并写进报告。
- **文档更正（Leader，main 上 `docs:` 提交）**：脚本版本口径、诊断 summary 的 29/28、过于绝对的触发源表述、时间笔误、写前检索结论、构建口径、§10 剩余风险。

教训（并入流程）：新加的测试若读取进程级可变状态、或依赖「刚释放的端口保持关闭」，在并行测试下会随机失败；评审与门禁各跑一次发现不了，需用 `scripts/test-flake-hunt.sh` 循环验证。
