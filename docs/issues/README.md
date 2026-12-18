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
