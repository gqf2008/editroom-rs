# 门禁与回归命令结果（fix/window-controls @ 5729954 + 证据提交）

binaries: 本 worktree 的 target `/Volumes/DataExt/tmp/cargo-targets/wincontrols-f7a873bc`；cargo 一律 `-j 2`。

| 命令 | 退出码 | 备注 |
| --- | --- | --- |
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` | 0 | |
| `cargo clippy -p editroom-app --all-targets --features evidence -j 2 -- -D warnings` | 0 | |
| `cargo test -p editroom-app -j 2` | 0 | 103 passed（`confirm::tests` 9 个，新增 4 个） |
| `scripts/api-snapshot.sh --check` | 0 | `docs/api/PUBLIC-API.md` 已重生成并在 5729954 提交 |
| `python3 scripts/dup-ledger.py --check` | 0 | no unlisted duplicates, 1 ledger row valid |
| `scripts/smoke.sh` | 0 | `captured 2940x1846 px, 17955 colours` / `SMOKE OK` |
| `scripts/e2e-wave3.sh` | 0 | `e2e-wave3 OK: 206 script steps, 8 screenshots` |
| `scripts/e2e-wave4.sh` | 0 | `e2e-wave4 OK: 104 script steps, 13 screenshots` |
| `scripts/e2e-p2.sh` | 1 (两次) | 第 [86] 步 range 导出 >180s；**改动前 main 基线二进制同样复现**（见 REPORT §4.4），非本次回归 |
| `scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app` | 0 | 100/100 轮全过，0 失败（见 `flake-hunt.log`） |

e2e 脚本的 `E2E_OUT_DIR` 指向本 worktree target 下的临时目录，不覆盖仓库里既有的证据目录。
`e2e-p2-fail-run2.log` 是失败日志；`two-export-branch.log` / `two-export-baseline-main.log` 是归因实验。
