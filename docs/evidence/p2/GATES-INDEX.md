# 门禁证据索引（docs/evidence/p2/*/gates → 最终门禁证据）

> 目的：把 Wave 1/2/3 分散在各流证据目录下的 `gates/` 日志归并成一张可追溯的索引，**不做大搬迁**
> （历史流的日志保持原位，避免打断已入库报告/REVIEW 的引用）。最终交付门禁以 `final-gates/` 为准。

## 1. 最终门禁证据（权威）

| 路径 | 运行时间 · HEAD | 状态 | 内容 |
| --- | --- | --- | --- |
| `docs/evidence/p2/final-gates/` | 2026-12-18 17:09 +0800 · `667c230` · uncommitted 0 | GATES GREEN（10/10=0） | `summary.txt` + `build.log` `test.log` `clippy.log` `fmt.log` `build-evidence.log` `clippy-evidence.log` `api-snapshot.log` `dup-ledger.log` `dup-selftest.log` `smoke.log` |

- 口径：`scripts/gates.sh`（`LOG_DIR=docs/evidence/p2/final-gates scripts/gates.sh`）逐条打印退出码；`summary.txt` 最后一行 `GATES GREEN` 表示 10 项全 0。
- 该目录是 Wave 2 各流合并后、Wave 3 开始前的最终基线；Wave 3 各工作流合并后由 Leader 在 `main` 上重新跑同一条命令并覆盖此目录（历史值在 git log 中）。
- Wave 3 C 自己的门禁/测试证据：本路在 `team/mcp3c` worktree 内跑（`CARGO_TARGET_DIR` 指向外盘 worktree target，`-j 2`）：
  - `cargo test -p editroom-mcp -j 2`
  - `cargo fmt --all -- --check`
  - `cargo clippy -p editroom-mcp -p editroom-media --all-targets -j 2 -- -D warnings`
  - `scripts/mcp-smoke.sh`（`MCP_SMOKE_LOG=docs/evidence/p2/mcp/mcp.log`）
  - `scripts/api-snapshot.sh --check && python3 scripts/dup-ledger.py --check`
  - 结果记录：`docs/evidence/p2/mcp/REPORT.md` §10（review 修复后为 lib 61 + flow 1 + http 9 + stdio 4；smoke 见 `mcp.log` 末行；长工程见 `wave3-mcp-export/REPORT.md`）。
  结果随合并后在 `main` 上由 `scripts/gates.sh` 统一复跑（最终数字以合并后的 `final-gates/summary.txt` 为准）。

## 2. 各流历史门禁目录（保留原位，不搬迁）

每流目录含同一组 10 个日志（`build/test/clippy/fmt/build-evidence/clippy-evidence/api-snapshot/dup-ledger/dup-selftest/smoke`）+ `summary.txt`；
`analysis` 与 `integration` 另有 `demo-media.log`。均为各自分支合并前/合并时在 worktree 跑出的记录，可能带当时未提交文件计数，看 `summary.txt` 头：

| 目录 | 时间 · HEAD | uncommitted | 结果 | 说明 |
| --- | --- | ---: | --- | --- |
| `p2/analysis/gates` | 2026-12-18 14:34 · `638686e` | 0 | GATES GREEN | analysis-parity |
| `p2/audio/gates` | 2026-12-18 14:44 · `602bfad` | 0 | GATES GREEN | audio-parity |
| `p2/core/gates` | 2026-12-18 14:57 · `b2ee3cf` | 0 | GATES GREEN | core-parity |
| `p2/e2e/gates` | 2026-12-18 17:06 · `694183d` | 0 | GATES GREEN | e2e-parity |
| `p2/integration/gates` | 2026-12-18 16:40 · `a3376b8` | 0 | GATES GREEN | integration-parity |
| `p2/magic/gates` | 2026-12-18 14:44 · `dc56528` | 0 | GATES GREEN | magic-parity |
| `p2/mcp/gates` | 2026-12-18 14:30 · `10d08cf` | 4 | GATES GREEN | mcp-parity（合并前） |
| `p2/render/gates` | 2026-12-18 14:28 · `4eb3662` | 18 | GATES GREEN | video-render（合并前） |
| `p2/ui/gates` | 2026-12-18 16:21 · `905d644` | 0 | GATES GREEN | ui-parity |

## 3. 合并说明

- **为什么保留两份**：各流 `gates/` 是分支评审时的证据（与它自己的 REPORT/REVIEW 行号对应）；`final-gates/` 是合并后 `main` 的权威基线。
  合并后的 `git log` 每个 merge commit 也记录了当时的门禁结果，可与此表互相核对。
- **刷新规则**：后续任何合入 `main` 的改动都应在合并后重跑 `LOG_DIR=docs/evidence/p2/final-gates scripts/gates.sh`，只覆盖 `final-gates/`，
  不改写各流历史目录；新增工作流（如 Wave 3 各路的 `docs/evidence/p2/wave3-*/`）在各自 REPORT 里给出结果，最终仍以 `final-gates/` 为准。
- **mcp-smoke 日志**：`docs/evidence/p2/mcp/mcp.log` 是外部客户端冒烟日志（由 `scripts/mcp-smoke.sh` 重出，脱敏、无机器路径/端口），
  汇总在 `p2/mcp/REPORT.md`；Wave 3 C 的 323 项冒烟结果见该文件最新 HEAD 行与 `p2/mcp/REPORT.md` Wave 3 节。
- Wave 3 其余路（A/B/D/E）的证据在 `docs/evidence/p2/wave3-*/REPORT.md`，其门禁/构建记录若未单列 `gates/` 子目录，以各 REPORT 引用的原始日志为准，
  合并后统一进 `final-gates/`。
