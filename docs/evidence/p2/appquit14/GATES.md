# 门禁结果 — issue 26（`team/appquit14`）

代码状态：`9fc659d`（原始实现 `28be399` + 评审 P2 修复；main `799c2ca`；文档/证据在其后单独提交）。日期 2026-12-22。
日志：`logs/gates/`（本轮复跑）；命令均由脚本捕获退出码，不经管道。

| 门禁 | 命令 | 退出码 | 证据 |
| --- | --- | --- | --- |
| fmt | `cargo fmt --all -- --check` | 0 | 终端记录（见交付报告） |
| clippy（workspace） | `cargo clippy --workspace --all-targets -j 3 -- -D warnings` | 0 | `logs/gates/clippy-workspace.log` |
| test（workspace） | `cargo test --workspace -j 3`（最终工作树复跑） | 0 | `logs/gates/test-workspace-summary.log`、`logs/gates/test-workspace.log`、`logs/gates/test-workspace.rc`：**1493 passed / 0 failed / 10 ignored**（含 app 单测 338） |
| 证据特性构建 | `cargo build -p editroom-app --features evidence -j 3` | 0 | `logs/gates/build-evidence.log` |
| 证据特性 clippy | `cargo clippy -p editroom-app --features evidence --all-targets -j 3 -- -D warnings` | 0 | `logs/gates/clippy-evidence.log` |
| API 快照 | `scripts/api-snapshot.sh --check` | 0 | `logs/gates/api-snapshot.log`（`docs/api/PUBLIC-API.md` 已随新公开 API 重生成） |
| 重复台账 | `scripts/dup-ledger.py --check` | 0 | `logs/gates/dup-ledger.log` |
| 重复台账自测 | `scripts/dup-ledger.py --selftest` | 0 | `logs/gates/dup-ledger-selftest.log` |
| 冒烟 | `ln -s /Volumes/DataExt/GitHub/editroom-rs/.media .media && CARGO_JOBS=3 scripts/smoke.sh`（跑完 `rm .media` 符号链接） | 0 | `logs/gates/smoke.log`：`SMOKE OK: window rendered a non-blank frame`、`captured 2940x1846 px, 202094 colours` |
| 真窗口 | `docs/evidence/p2/appquit14/tools/run.sh`（解锁会话，最终二进制 sha256 `388a8de3…`，16:52:58–16:53:54） | 0（PASS=7 FAIL=0；T1 `--stats` 恰好 1 行；13 张截图全部本轮 rc=0 新写 mtime 16:53:07–16:53:53） | `logs/run.log`、`shots/`、`logs/cases/` |

说明：`--selftest` 的负向夹具会先打印 `UNLISTED duplicate: ...planted_copy.rs ~ ...real_models.rs`（预期输出），
随后打印 `selftest ok` 并退出 0。
本次证据完整性修复（`tools/run.sh` 的 fresh-shot 检查、`frontpid`、T6 重拍）只改 `tools/` 与证据文件，未改
`crates/` 产品代码（`git diff 9fc659d -- crates/` 为空），因此上面的 fmt/clippy/test/smoke 结果仍对应同一产品代码；
`tools/*.sh` 已 `bash -n` 检查，`run.sh` 已端到端重跑（16:52:58–16:53:54，PASS=7 FAIL=0，13 张截图全部本轮 rc=0 新写）。
