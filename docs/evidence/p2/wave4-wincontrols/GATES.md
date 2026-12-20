# 门禁与回归命令结果（fix/window-controls）

binaries: 本 worktree 的 target `/Volumes/DataExt/tmp/cargo-targets/wincontrols-f7a873bc`；cargo 一律 `-j 2`。
评审修复（ACCEPT WITH CHANGES）后的代码提交：`ef61a7d`（同步退出 + 全局 Quit 回退 + P2），文档 `5a0e885`。

## 评审修复后（ef61a7d 的代码；gates 运行时工作树 = ef61a7d + 5a0e885 内容，仅证据文档随后更新）

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `CARGO_JOBS=2 scripts/gates.sh`（完整 workspace） | 0 | `GATES GREEN`，10/10 gate exit 0：build=0 test=0 clippy=0 fmt=0 build-evidence=0 clippy-evidence=0 api-snapshot=0 dup-ledger=0 dup-selftest=0 smoke=0；原文见 `gates-workspace-summary.txt` |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo clippy -p editroom-app --all-targets --features evidence -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -j 2` | 0 | **109 passed**（`confirm::tests` 9 + `content::tests` 新增 6 个 Workspace 级退出测试） |
| `scripts/api-snapshot.sh --check` | 0 | `docs/api/PUBLIC-API.md` 已重生成（`quit_from_menu` 替换 `request_quit`）并在 ef61a7d 提交 |
| `python3 scripts/dup-ledger.py --check` | 0 | no unlisted duplicates, 1 ledger row valid |
| `scripts/smoke.sh` | 0 | `SMOKE OK: window rendered a non-blank frame` |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app` | 0 | 100/100 轮全过，`verdict: stable`（`flake-hunt.log`） |

## 评审修复前（a44f4a4 及之前；原生标题栏与退出流程的回归证据）

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `scripts/e2e-wave3.sh` | 0 | `e2e-wave3 OK: 206 script steps, 8 screenshots`（`e2e-wave3.log`） |
| `scripts/e2e-wave4.sh` | 0 | `e2e-wave4 OK: 104 script steps, 13 screenshots`（`e2e-wave4.log`） |
| `scripts/e2e-p2.sh` | 1（两次） | 第 [86] 步 range 导出 >180s；改动前 main 基线二进制同样复现（见 REPORT §4.4），非本次回归 |
| `scripts/smoke.sh` | 0 | `captured 2940x1846 px, 17955 colours` |

e2e 脚本的 `E2E_OUT_DIR` 指向本 worktree target 下的临时目录，不覆盖仓库里既有的证据目录。
`e2e-p2-fail-run{1,2}.log` 是失败日志；`two-export-branch.log` / `two-export-baseline-main.log` 与
`two-export-baseline-main.provenance.txt` 是归因实验。评审修复只改了退出/关窗路径（未改 script/capture/
标题栏版本），e2e-wave3/wave4 未在 ef61a7d 上重跑。
