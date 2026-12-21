# media-flake10 — issue 42：`editroom-media` 并行测试计数 flake · 2026-12-21

分支 `team/media-flake10`（基线 `main` `798c280`）。
机器 Apple M4（macOS 27.2.0 arm64）· Rust 1.100.0 · FFmpeg 8.1（libavcodec 62.28.100）。
构建/测试期间没有并发编译（cargo 命令均 `-j 3`）。

## 现象与根因

`crates/editroom-media/src/pool.rs` 的 `#[cfg(test)] mod tests` 装了一个进程级计数分配器
（`#[global_allocator] static ALLOCATOR: Counting` + `static BIG_ALLOCATIONS`，统计 ≥1 MiB 的 Rust 堆分配），
两个测试 `steady_playback_allocates_no_frame_buffers`（断言一秒稳定播放内 `big == 0`）与
`seeking_past_a_long_gop_recycles_the_skipped_frames`（断言 seek 窗口 `big <= 8`）都在同一个
`editroom-media` **单测二进制**里跑，默认并行（`#[test]` 线程 = 核数）。计数是进程级的，不区分线程：

- 两个测试同时启动：steady 的预热窗口 0–1.5 s 与 seek 的测量窗口 0.8–2.0 s（0.8 s 取快照、2.0 s 读数）重叠。
  steady 预热时解码线程分配 1280x720 帧缓冲（每帧 3.5 MiB），seek 换池时也会再分配几个缓冲。
  正常调度下 steady 的预热分配在 seek 0.8 s 快照之前就完成了、seek 的 post-seek 分配也在 steady 1.5 s 快照之前完成，
  所以 Wave 4 的 100 轮单独跑 lib 二进制是 0 失败（`docs/REVIEW-P4.md` P2 残留备注）；
  机器有负载、线程起跑错开时，这些 3.5 MiB 分配就会落进另一个测试的窗口 → `big` 超阈值 → 偶发失败
  （Wave 9 ui-shell9/misc9 首轮各见一次，见各自 REPORT）。
- 同二进制内其它单测的分配都低于 1 MiB（`audio.rs` 4 s 16 kHz 解码 256 KiB、`mix.rs` 1 s 立体声 384 KiB、
  `frame.rs` 320x180 缩放 230 KiB、`video.rs` 64x64 夹具），所以直接污染源就是共享同一进程计数的这对测试本身。

## 写前检索与复用

| 候选既有实现 | 位置 | 结论 |
| --- | --- | --- |
| 计数分配器测试的隔离方式（独立集成测试二进制 + `#[global_allocator]` + 互斥锁串行） | `crates/editroom-export/tests/streaming_audio_memory.rs:16-75`（`Counting`/`LIVE`）、`:153-155`（`scratch_lock`）、`:158`（唯一测试） | **复用**：本次按同一组织方式把两个分配计数测试搬到 `crates/editroom-media/tests/pool_allocations.rs`，计数分配器只在该二进制生效，两个测试用 `OnceLock<Mutex<()>>` 串行 |
| 测试夹具构建（ffmpeg CLI + `CARGO_TARGET_DIR`/`CARGO_TARGET_TMPDIR` 下的共享目录、临时名 + 一次 rename 发布、失败/缺 ffmpeg 时打印 `skipping:`） | `crates/editroom-media/tests/common/mod.rs:86`（`extra_clip`）、`:357`（`ffmpeg_bin`）、`:397`（`media_dir`） | **复用**：新测试用 `common::extra_clip` + 同名夹具（`pool-steady-720p30.mp4`、`pool-seek-longgop.mp4`，复用已有缓存）；删除 `pool.rs` 里重复的 `ffmpeg_bin`/`clip_with_gop`（小差异：`extra_clip` 在 `CARGO_TARGET_DIR` 未设时回退 cargo 为集成测试设置的 `CARGO_TARGET_TMPDIR`，仍不写 `/tmp` 或 `$HOME`；临时名带 pid+计数器+时间戳） |
| 测试二进制循环跑 N 轮的脚本（只跑已编译二进制、看门狗、汇总失败用例） | `scripts/test-flake-hunt.sh` | **复用**：50 轮稳定性循环直接用它（`--runs 50 --jobs 3`） |
| 池本身的白盒测试（`FramePool` 是 `pub(crate)`） | `crates/editroom-media/src/pool.rs:57` 测试模块 | **保留**在单测模块（`take_and_put_round_trips_the_buffer`、`buckets_hold_at_most_the_budget`、`wrongly_sized_buffers_are_not_stored`）；分配计数测试只用公开 API，不需要放宽可见性 |
| 其它 `#[global_allocator]` / `BIG_ALLOCATIONS` | 全仓 `grep -rn "global_allocator\|GlobalAlloc\|BIG_ALLOCATIONS"` | 只有上面两个文件；`editroom-export` 那个本来就在独立集成测试二进制里（单个测试 + 互斥锁），不存在同类 flake，未改 |

## 改动

- `crates/editroom-media/src/pool.rs`：删去单测模块里的计数分配器、`BIG`/`BIG_ALLOCATIONS`/`Counting`/`note`、
  两个分配计数测试及它们专用的 `ffmpeg_bin`/`clip_with_gop`/`timeline_for`/`silent_options`；保留 3 个 `FramePool` 白盒测试。
- `crates/editroom-media/tests/pool_allocations.rs`（新增）：上述两个测试原样搬入独立集成测试二进制
  （计数分配器 + `#[global_allocator]`），断言一律不变（`big == 0`、`big <= 8`、`warm_up >= 1`、帧数下限按窗口折算）；
  新增 `allocation_lock()`（`OnceLock<Mutex<()>>`）串行化两个测试（同一进程一个计数；毒化锁也取到，避免一个断言失败级联另一个）。
  夹具用 `common::extra_clip` 生成。
- **不改生产逻辑**，不加环境变量行为开关；跳过条件与原来一致（缺 ffmpeg/目标目录/编码失败时打印 `skipping:` 并返回，不伪造通过）。

## 红→绿 / 稳定性证据

- **红**：旧代码结构即根因（两个计数测试与其它单测共享 lib 测试二进制的进程级 `BIG_ALLOCATIONS`，且两者并行）；
  Wave 9 `ui-shell9`/`misc9` 全量测试首轮各失败一次、隔离/重跑通过（见 `docs/evidence/p2/ui-shell9/REPORT.md:83`、
  同目录 `misc9/REPORT.md`、`docs/issues/README.md` #42）。本次未在旧代码上再复现出红（Wave 4 曾 100 轮 0 失败，属低概率调度竞态），
  修复按「计数不再存在于与其它测试共享的二进制」在结构上消除。
- **绿（新二进制 50 轮）**：`CARGO_JOBS=3 scripts/test-flake-hunt.sh --runs 50 --jobs 3 -p editroom-media --test pool_allocations`
  → 50/50 通过，`tests=2`，15:16:48–15:20:49（每轮约 5.5 s，互斥串行）；日志 `hunt-pool_allocations-x50.log`
  （`summary: runs=50 failed_runs=0` / `verdict: stable (exit 0)`），失败目录 `failures-pool_allocations/` 为空。
- **绿（`editroom-media --lib` 50 轮）**：同脚本 `-p editroom-media --lib --runs 50`
  → 50/50 通过，`tests=42`（旧 44 个减去搬走的 2 个），15:20:55–15:21:05；日志 `hunt-media-lib-x50.log`，
  每轮明细 `hunt-media-lib-x50.stdout`，`failures-lib/` 为空。
- **绿（全量 workspace ×3）**：`cargo test --workspace -j 3` 顺序跑三次（日志 `test-workspace-run{1,2,3}.log`）：

  | 轮 | 退出码 | 耗时 | 测试二进制 | passed | failed |
  | --- | ---: | ---: | ---: | ---: | ---: |
  | 1 | 0 | 853 s（含本 worktree 首次全量编译） | 77 | 1423 | 0 |
  | 2 | 0 | 157 s | 77 | 1423 | 0 |
  | 3 | 0 | 144 s | 77 | 1423 | 0 |

  每轮 `tests/pool_allocations.rs` 都作为独立二进制跑 2 tests（串行，约 5 s，见日志 `Running tests/pool_allocations.rs` 段），
  `editroom-media` lib 里只有 3 个 `pool::tests` 白盒测试。

## 门禁（干净工作树，本分支改动后）

| 命令 | 退出码 | 日志 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | `fmt.txt` |
| `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `clippy-workspace.log` |
| `cargo test --workspace -j 3` | 0（3 轮见上） | `test-workspace-run{1,2,3}.log` |
| `cargo build -p editroom-app --features evidence -j 3` | 0 | `build-evidence.log` |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `clippy-evidence.log` |
| `scripts/api-snapshot.sh --check` | 0 | `api-snapshot.txt` |
| `scripts/dup-ledger.py --check` | 0 | `dup-ledger.txt` |
| `scripts/dup-ledger.py --selftest` | 0 | `dup-ledger-selftest.txt` |
| `CARGO_JOBS=3 scripts/smoke.sh`（临时 `.media` 符号链接，跑完已删） | 0（`SMOKE OK: window rendered a non-blank frame`） | `smoke.log` |

## 未验证 / 剩余风险

- 没有在 Windows/Linux 实机跑（本分支只改测试组织；Linux 上 `common::media_dir` 与 `ffmpeg_bin` 既有逻辑未变）。
- 缺 ffmpeg 或没有可写目标目录时这两个测试仍按既有语义打印 `skipping:` 跳过。
- `pool_allocations` 里两个测试因互斥串行比原先并行多花约 2–3 s（全量 workspace 测试里单独二进制约 5 s），可接受。
- 其它 crate 未发现同类进程级分配计数（见上表检索结论）；`editroom-export/tests/streaming_audio_memory.rs` 本已隔离。
