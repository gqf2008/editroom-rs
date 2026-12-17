# issues

项目没有 tracker（Owner 决定不建远端）。需要跨人、跨团队跟进或暂时做不了的事项先记在这里，
一行一条：编号、事项、来源、验收标准、状态。tracker 就绪后迁成正式 issue。

| 编号 | 事项 | 来源 | 验收标准 | 状态 |
| --- | --- | --- | --- | --- |
| 1 | 在**未锁屏**会话里补测 Spike A 的 `realtime` / `max` / `upload` 与 Spike B 的 `live` | `docs/ARCHITECTURE.md` §9 U1 | `spikes/*/run_all.sh` 在解锁状态下跑完，表里没有 `exit 2` 行；数字写进两个 README | 待办（需有人在机器前解锁） |
| 2 | 用 `screencapture` 补一张真实的 `editroom-app` 窗口截图 | 验收条件 | `docs/evidence/` 里多一张 `screencapture` 产出的 PNG，非空白 | 待办（同上） |
| 3 | 端到端校准音频输出延迟（虚拟音频设备或手机录像） | `ARCHITECTURE.md` §9 U2 | 实测「听到」的时刻与 `heard(X)` 模型差 ≤ 2 ms | 待办 |
| 4 | 在 Windows 与 Linux 机器上跑通门禁与 Spike A | `ARCHITECTURE.md` §9 U3 | 三平台 `scripts/gates.sh` 退出码 0 | 待办 |
