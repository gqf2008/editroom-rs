# Wave 3 settings-base — 文件式行为开关基座

- crate：`crates/editroom-settings`（依赖仅 `serde_json =1.0.157`，MIT OR Apache-2.0，已在 lock；`#![forbid(unsafe_code)]`）。
- 模块：`keys.rs`（20 键表）、`value.rs`（标量/强转）、`path.rs`（三平台路径 + `EDITROOM_SETTINGS_PATH` 测试路径覆盖）、`error.rs`、`store.rs`（热加载缓存、原子写、损坏/不可读处理、stamp、snapshot）。
- 测试：lib 13 + `tests/keys.rs` 3 + `tests/settings_file.rs` 19 + `tests/threads.rs` 4（含并发读写与子进程路径覆盖），全部通过；`cargo clippy -p editroom-settings --all-targets -- -D warnings` 0。
- 配额中断记录：原成员于 17:57 被 429 终止（WIP 314703c 只含 RED 骨架 store）；Leader 单会话补齐 `store.rs` 实现、修复 3 个预置模块/测试问题（`path.rs` 空 HOME 处理、`value.rs` 2^53 浮点测试用例、`threads.rs` 并发断言与作用域线程）并落地。
- 仍待（Wave 3 恢复后由各路线接入）：`editroom-magic` 迁移（移除 `EDITROOM_MAGIC_REMOTE`/`EDITROOM_MAGIC_ALLOW_INSECURE_HTTP` env 读取，改读 `magic.*`）；`editroom-mcp` 读 `mcp.*`；`editroom-analysis` 读 `analysis.*`；`editroom-app` Settings 面板与工具栏开关读写设置文件并热加载。
