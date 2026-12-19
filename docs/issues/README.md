# issues

项目没有 tracker（Owner 决定不建远端）。需要跨人、跨团队跟进或暂时做不了的事项先记在这里，
一行一条：编号、事项、来源、验收标准、状态。tracker 就绪后迁成正式 issue。

| 编号 | 事项 | 来源 | 验收标准 | 状态 |
| --- | --- | --- | --- | --- |
| 1 | 在**未锁屏**会话里补测 Spike A 的 `realtime` / `max` / `upload` 与 Spike B 的 `live` | `docs/ARCHITECTURE.md` §9 U1；评审 A-5 | `spikes/*/run_all.sh` 在解锁状态下跑完，表里没有 `exit 2` 行；数字写进两个 README 和 §5 | 待办（需有人在机器前解锁） |
| 2 | 用 `screencapture` 补一张真实的 `editroom-app` 窗口截图；或者由 Owner 明确接受现有的离屏渲染图替代验收原文 | 验收条件；评审 D-1 | (a) `docs/evidence/` 里多一张 `screencapture` 产出的非空白 PNG；或 (b) Owner 的决定记进 `docs/decisions.md` | 待办（需 Owner 决定；(a) 还需解锁会话） |
| 3 | 端到端校准音频输出延迟（虚拟音频设备或手机录像） | `docs/ARCHITECTURE.md` §9 U2 | 实测「听到」的时刻与 `heard(X)` 模型差 ≤ 2 ms | 待办 |
| 4 | 在 Windows 与 Linux 机器上跑通门禁与 Spike A（含 Linux 的 `x11` / `wayland` 特性） | `docs/ARCHITECTURE.md` §9 U3；评审 B-1 | 三平台 `scripts/gates.sh` 退出码 0 | 待办（没有机器） |
| 5 | P1 开工前按顺序做四项前置：上屏补测（第 1 条）→ 延迟校准（第 3 条）→ 硬解 spike → 时间线画布 spike；片源换成 ≥ 60 s 不循环的 | `docs/ARCHITECTURE.md` §6；评审 D-7 | 四项各有入库的实测数字，之后才锁 P1 的数字验收 | 待办 |
| 6 | P1 播放器：帧缓冲池化；流中途色域变化时重建 swscale | `docs/ARCHITECTURE.md` §4.3、§9 R6；评审 A-8、C-3 | 播放器运行期间稳定状态下没有每帧的缓冲分配；色域变化的片源颜色正确 | 待办（P1 设计项） |
| 7 | app 导出面板缺少裁剪中心（reframe centre）输入与对应的预览叠加层；当前 app 合成导出固定用中心 (0.5, 0.5) | Wave 3 评审 P2-12；`editroom-app/backend/export_composed.rs` | 导出面板可设 `reframe` 中心并在预览里显示裁剪框；`ExportRequest` 带上中心并传给 `RenderSpec::reframe`；E2E 覆盖 | 待办 |
| 8 | A 路收尾小项：scrub cpal error 回调限频（只记一次）；`SetLut` 无 `.cube` 后缀与 inspector 只识别 `*.cube` 不一致（统一之一）；`TextSize` 滑块 12..600 与编辑器范围 1..4096 的显示上限；`SETTINGS.md` MCP/download 描述细节可恢复 | `docs/REVIEW-P3.md`（A 小节） | 四项各有小修+测试/文档同步；门禁绿 | 待办 |
| 9 | 长工程多轨音频导出 PCM 内存线性增长：1h 双轨外推 ~7.8 GiB（未实跑）；导出 WAV 仅在 MCP 同步路径 | `docs/evidence/p2/wave3-mcp-export/REPORT.md` | 流式/分块混音或明确内存上限与分块导出，1h 双轨实测峰值受控（如 <512 MiB） | 待办（已知技术债） |
| 10 | 真实上屏测量：真实 editor 窗口 screencapture、真上屏 present 帧率、可听设备时钟下音画同步（21:36 仍锁屏；需 Screen Recording 权限） | Wave 3 E；`docs/evidence/p2/wave3-platform/REPORT.md` | 未锁屏且有权限时 `scripts/onscreen-capture.sh` 产出真实窗口图；spike realtime/max/upload 与 live/音画同步数字入库 | 基本完成（2026-12-19，`team/onscreen4`，`docs/evidence/p2/wave3-onscreen/REPORT.md`）：解锁会话 6 张 2940×1846 真窗口 PNG（`onscreen-capture.sh` 修 `window_info` 窗口选择与 magic 提示）+ Spike A realtime 30.0 fps / max 1080p 60.0、4K 58.4–58.5 fps / upload 60.0 fps + Spike B `live` 60 Hz（mean +4.02 ms 含 4.17 ms 设计 lead、p95 4.14、max 9.39、drift −0.12）；**剩余**：默认输出为 ToDesk Virtual Audio（非内置扬声器），未测可听扬声器路径与绝对延迟物理校准（issue 3 / §9 U2） |
| 11 | Linux 平台收尾：`scripts/smoke.sh` 在 Linux 失败（GPUI 0.3.0 未实现 `render_to_image`）；`package-linux.sh`/AppImage、Wayland、Xvfb 下 E2E、合并后完整 8 门禁 Linux 重跑未做；Windows 实机验证（`spikes/a-video-to-gpui` libc::rusage、`locate_ffmpeg` 无 `.exe`、`$HOME` 路径、非 Unix 进程组） | Wave 3 E；`docs/PLATFORM.md` §1.5/§2.4 | Xvfb 抓图路径替代/实现 Linux 截图；Linux 打包与 Wayland/E2E 验证；Windows 真机或交叉编译全 workspace | 待办 |
| 12 | `scripts/onscreen-capture.sh` 偶发抓到的画面状态与脚本步骤不符（2026-12-19 01:05 那轮：01 显示 playhead 0:41:08 且预览黑、03 无 Export 面板；同命令 01:07 重跑正常） | `docs/evidence/p2/wave3-onscreen/REPORT.md` §1.2、§4；原始证据 `logs/abnormal-run3/` | 定位根因并修复，或连续 N 次（建议 ≥5 次解锁会话完整跑）不可复现后关闭；期间重跑若复现需保留 PNG 与 capture.log | 待办（原因未定位，触发条件未知；移除条件：定位并修复或连续 ≥5 次不可复现） |
| 13 | 门禁随机变红（flake）：`editroom-app` 单测二进制并行跑时 `compose_reuses_the_cached_render_…` 约 14%/次失败（进程级 `CACHED_RENDER_BUILDS` 被别的测试起的 preview worker 线程 +1）；`run_provider_check_validates_…_probes_local_endpoints` 依赖「刚释放的临时端口现在连不上」（Leader 观察到 1 次 `reachable in 0 ms`；本机 macOS 的顺序端口分配下并行 `bind(0)` 拿不到该端口，触发源未定位，但写法本身依赖内核未承诺的行为） | `scripts/gates.sh` test 门禁在 `main` 8801d6f 变红（代码未变）；`docs/evidence/p2/flake-hunt/REPORT.md` | 同一二进制循环 ≥300 次 0 失败（`scripts/test-flake-hunt.sh`）；workspace 其它测试二进制各 ≥50 次 0 失败；修复不用 sleep/重试/放宽断言 | 已修复（`fix/test-flakes`：计数器改 thread-local；closed 端点改用临时端口范围之外、bind 验证过的端口；app ×300 与其余 50 个二进制 ×50 的结果见 REPORT §6） |
| 14 | flake 修复的剩余项（评审 `review-fix-test-flakes` P2-5/6/7/8）：`scripts/test-flake-hunt.sh` 的 `--runs 0` 被判成 stable；单轮无看门狗；`target-dir.sh` 在 `cd "$repo"` 之前 source（按调用者 cwd 选 target，仓库级既有写法）；在拦截型代理 / 网络扩展对 loopback connect 代答的机器上，两个探测测试会必现失败，长期方案是把探测做成可注入 | `docs/evidence/p2/flake-hunt/REPORT.md` §10 | `--runs` 下限校验（<1 退出 2）；每轮看门狗并记 FAILED；需要时改 `probe_addresses` 接受 connect 闭包并用假 probe 断言文案；均有测试且门禁绿 | 待办（低优先） |
