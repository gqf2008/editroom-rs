# captions wait 15 — offline caption test flake fix report

- Branch: `team/captions-wait15` (worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/captions-wait15`)
- Base: `14e1582` (main)
- Fix commit: `b7fd6f9` — `test(captions): wait for the worker with a wall-clock deadline instead of 2000 yields`
- Target dir used: `/Volumes/DataExt/tmp/cargo-targets/captions-wait15-db2bfdfb`

## 根因（Root cause）

`crates/editroom-app/src/backend/editor/captions.rs` 的
`backend::editor::captions::tests::offline_caption_asset_is_picked_up_when_its_file_appears`
在媒体文件出现、`refresh_captions_with_config` 启动 caption worker 后，用：

```rust
for _ in 0..2000 {
    if !job_running(&backend) { break; }
    refresh_captions_with_config(&mut backend, revision, config.clone());
    std::thread::yield_now();
}
```

等待 worker 结束。这是**固定次数**的 yield 自旋，没有任何时间界。实测在本机（10 核）
这 2000 次循环（每次都含一次 refresh/poll）总耗时只有 **984 µs**（见下）。
`-j 8` 全量并行测试时，刚 spawn 的 worker 线程完全可能超过约 1 ms 才被调度执行
（或没来得及把 `Index`/`Finished` 送进 channel），循环便提前退出；此时
`job_running(&backend)` 仍为 `true`、`captions.provider` 仍为 `None`，于是
`compute_status` 给出 `CaptionStatusView::Listening { done: 0, total: 1 }`，
而 `captions_view` 的断言要求 `Unavailable { .. }`，正是门禁中观察到的失败信息。
没有发现 poll 消息顺序或生产状态机的缺陷：worker 一旦被调度，消息与状态是正确的。

## 复现证据（失败先行）

1. 旧循环 + 真实 CPU 负载（20 个忙循环进程，机器 10 核）跑 200 次该测试：
   `passes=200 fails=0`（见 `repro-old-stress-summary.txt`）。说明单纯压满 CPU 很难稳定
   命中原时序窗口，但不是反证。
2. 确定性复现（临时改动，验证后已全部还原，未进入提交）：在 `run_worker` 入口临时注入
   `sleep(50ms)` 模拟 worker 延迟被调度，并在测试循环后打印耗时与 `job_running`。
   旧循环 3/3 稳定失败，输出：
   ```
   TEMP-REPRO: 2000-yield loop took 984.125µs; job_running=true
   panicked at crates/editroom-app/src/backend/editor/captions.rs:1427:9:
   worker ran and reported the missing provider: Listening { done: 0, total: 1 }
   ```
   与干净 main 门禁报告的 panic 信息完全一致（见 `repro-injected-delay-{1,2,3}.log`）。
3. 同一 50 ms 注入延迟下换成修复后的循环：10/10 通过
   （`repro-fixed-injected-delay-summary.txt`）。

## 修复

只改测试等待逻辑，未改生产代码，未删除或放宽 `Unavailable { .. }` 断言：

- 改为 10 秒 wall-clock deadline 的 `while job_running(&backend)`：每轮调用
  `refresh_captions_with_config` 轮询 worker 消息，仍运行则 `sleep(2ms)`（不再自旋 yield）；
- 循环后先 `assert!(!job_running(&backend), "the caption worker finished within the wait deadline")`，
  再执行原来的 `matches!(view.status, CaptionStatusView::Unavailable { .. })` 断言。

复用结论：本仓库已有同型模式——`crates/editroom-app/src/backend/editor.rs:3120`
（10 s deadline + `sleep(2ms)` 轮询 + `assert!(job finished)`）。此处直接沿用同一写法，
单点测试内联即可，未抽象公共 helper。

## 同类等待逻辑排查

- `grep -rn 'yield_now\|0\.\.2000' crates/editroom-app/src`：仅命中本次测试的 yield 循环，
  以及 `crates/editroom-app/src/cli.rs:491` 的 `0..400` 循环。后者每轮 `sleep(25ms)`，
  总预算约 10 s 且是时间有界的轮询，不是固定次数 yield 自旋，予以保留。
- `crates/editroom-app/src/backend/editor.rs:3120` 已是 deadline 写法。
- `crates/editroom-media/src/ring.rs` 的 `yield_now` 是环形缓冲同步原语，不是测试等待。
- app 中未发现其它同型固定次数 yield 等待。

## 验证结果（全部在 worktree 自身 target 上执行）

| 检查 | 结果 | 证据 |
| --- | --- | --- |
| 修复后单测循环 + 20 个 CPU 忙循环，300 次 | `passes=300 fails=0` | `fixed-stress-summary.txt` |
| 修复循环 + 临时注入 50 ms worker 延迟，10 次 | `pass=10 fail=0` | `repro-fixed-injected-delay-summary.txt` |
| `cargo test -p editroom-app --bin editroom-app -j 3` | rc=0，338 passed / 0 failed | `app-tests-run1.log` |
| `cargo test --workspace -j 3` 第 1 次 | rc=0，1493 passed / 0 failed | `workspace-test-run1.log` |
| `cargo test --workspace -j 3` 第 2 次 | rc=0，1493 passed / 0 failed | `workspace-test-run2.log` / `.rc` |
| `cargo fmt --all -- --check` | rc=0 | 见下方 `individual-gates` 与 gates `fmt.log` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | rc=0 | `clippy-workspace.log` / `.rc` |
| evidence 构建 + clippy | build=0, clippy_evidence=0 | `evidence-build.log`, `evidence-clippy.log`, `individual-gates.rc` |
| `scripts/api-snapshot.sh --check` | 0 | `api-snapshot.log` |
| `python3 scripts/dup-ledger.py --check` / `--selftest` | 0 / 0 | `dup-check.log`, `dup-selftest.log` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接，跑完已删） | 0（SMOKE OK） | `smoke.log` |
| `CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/captions-wait15/gates scripts/gates.sh` | rc=0，10 项全 0，GATES GREEN | `gates.rc`, `gates/summary.txt` |

gates 摘要（HEAD `b7fd6f9`，在报告文件提交之前运行；报告为纯文档变更）：
```
build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0
api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0
GATES GREEN
```

## 剩余风险 / 未验证

- 10 秒 deadline 在极端线程饥饿下仍可能触发；届时会以明确的
  `the caption worker finished within the wait deadline` 断言失败，而不是错误的状态断言。
  本机 300 次受压单测 + 两次全量 workspace 测试 + gates 未出现。
- 仅在 macOS（10 核）验证，未在 Linux / Windows 跑该测试。
- 干净 main 门禁当时的一次性 flake 无法仅靠 CPU 压测复现（旧循环 200 次均通过）；
  根因结论由确定性注入延迟复现（3/3 失败）与循环耗时实测（984 µs）支撑。
