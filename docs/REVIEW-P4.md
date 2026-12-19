# Wave 4 独立评审记录（遗留项收尾）

> 与 `docs/REVIEW-P3.md` 同一纪律：作者不自评，独立评审代理只读评审，结论 `ACCEPT` / `ACCEPT WITH CHANGES` / `REJECT`，
> P0/P1 修复或给出书面处置，修复后由原评审者复核 delta。评审工作稿在 `/Volumes/DataExt/tmp/review-wave4-*.md`。
> 计划：`docs/LEFTOVERS-PLAN.md`（`6b4c2c2`）。

## 总览

| 路 | 分支 | 评审结论 | 修复后复核 | 合并提交 |
| --- | --- | --- | --- | --- |
| D 下载加固 + 工具/文档 | `team/tools-parity4` | ACCEPT WITH CHANGES（无 P0/P1，P2×4） | ACCEPT | `76698eb` |
| A 分析 | `team/analysis-parity4` | ACCEPT WITH CHANGES（P1×2 + P2） | 修复中 | — |
| U 界面 | `team/ui-parity4` | 评审中 | — | — |
| X 导出 | `team/export-parity4` | 进行中 | — | — |
| P 平台 | `team/platform-parity4` | 进行中 | — | — |
| R 渲染 | `team/render-parity4` | 22:38 被 429 限流终止（无改动），名额空出后重派 | — | — |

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
