# Wave 4 — 路线 D：下载加固、flake 工具、issue 6 核实与文档回填

分支 `team/tools-parity4`（worktree `.worktrees/tools4`，基线 `main 6b4c2c2`）。
范围：`download_media` 的 DNS 重绑定固定解析；Windows `Sources.txt` 的 TOCTOU；issue 14 的脚本部分；
issue 6 的核实与处置；两个 spike README 与 `docs/ARCHITECTURE.md` §5/§9 的解锁会话数字回填。
没有新增任何行为开关 / 环境变量；没有改 `editroom-settings`；没有动别人的文件（见 §9 清单）。

## 1. `download_media`：校验通过的地址固定用于实际连接（DNS 重绑定）

**改了什么**（`crates/editroom-mcp/src/download.rs`）
- 校验步骤 `validate_parsed_url` 现在**返回**它解析并检查过的 `Vec<SocketAddr>`（IP 字面量就是那一个地址；
  域名走 `Lookup` 查一次；`http://localhost` 同样解析一次并要求**所有**地址都是 loopback —— 以前这个分支不解析，
  等于把「loopback 主机名」交给 ureq 自己再解析）。`Target { url, addrs }` 把两者绑在一起，重定向每一跳也重新生成它。
- 每一跳新建一个 ureq agent：`AgentBuilder::resolver(pinned_resolver(&url, &addrs))`。这个解析器只对 URL 自己的
  `host:port`（ureq `connect_host` 传给解析器的 `netloc`：`host_str()`，IPv6 带方括号，显式端口或 scheme 默认端口）
  回答校验过的地址表，**其它任何名字一律报错**（将来若误配代理也会 fail-closed，而不是绕开校验去解析），
  所以 ureq 打开 socket 时不会再查一次 DNS：校验之后解析结果变化（重绑定）到不了 connect。
- TLS 不变：ureq 的 `connect_https` 仍用 URL 的 `host_str()` 建 `ServerName`（SNI 与证书校验按主机名），
  `Host` 头仍来自 URL；被固定的只是 TCP 对端地址。`https` 只接受 https、明文 http 只接受 loopback 的规则不变。

**测试**（`crates/editroom-mcp/src/download.rs` 单测）
- `the_connection_is_pinned_to_the_validated_addresses_even_if_the_answers_change`：注入的解析器第 1 次回答测试服务器的地址
  （端口与 URL 不同，URL 端口无人监听），以后每次回答都给一个私有地址；断言下载成功、解析只发生 1 次、服务器只收到 1 个连接。
  没有固定解析时 ureq 会走系统解析去连 URL 端口（失败）；若连接前再解析一次，私有地址会被策略拒绝且计数变成 2。
- `pinned_resolver_answers_only_the_validated_host`：解析器只认 URL 自己的 `host:port`（含 IPv6 方括号与默认端口），其它 host/port/地址字面量一律 `Err`。
- `an_ipv6_literal_loopback_url_connects_through_the_pinned_resolver`：`http://[::1]:port` 经固定解析器端到端成功（验证方括号 netloc 与 ureq 一致）。
- `http_localhost_whose_lookups_leave_loopback_is_refused`：`localhost` 只要有一个非 loopback 回答就拒绝。
- `a_redirect_within_loopback_is_followed_through_a_pinned_agent`：302 → 回环新路径，每一跳用新的固定 agent 跟随。
- 既有负向测试（302 到远程明文 http / 私有 https、重定向环、超限）全部保留并通过。
- 冒烟（`scripts/mcp-smoke.py`）新增 `http://localhost:<port>` 下载成功用例（走固定解析器的主机名路径）。

**写前检索**：ureq 2.12.1 自带 `AgentBuilder::resolver` / `ureq::Resolver`（registry `src/agent.rs:400`、`src/resolve.rs`、
`src/stream.rs:334` `connect_https`）；仓库里没有既有的解析器/固定地址代码（`grep -rn resolver crates --include='*.rs'` 无命中），
所以复用它而不是自写 socket + TLS 路径（那样要自己维护 rustls SNI/证书校验）。

**未验证**：真实公网 https 下载仍没测（本机测试只用回环服务器）；TLS 主机名校验走 ureq 自己未改的路径，测试里没有 TLS 服务器。
DNS 解析本身没有超时（与改动前一样，ureq 对解析没有截止时间）。

## 2. `Sources.txt`：不跟随链接的打开（Windows TOCTOU）

**改了什么**（`crates/editroom-mcp/src/download.rs::open_sources_note`）
- 打开与「是不是普通文件」的检查合并成一步，检查的是**拿到的句柄**而不是名字（`symlink_metadata` 预检保留，用于清晰报错）：
  - Unix：`O_NOFOLLOW` 保持，另加 `O_NONBLOCK`（见下）与句柄 `metadata()` 的 `is_file() && !is_symlink()` 检查。
  - Windows：`OpenOptionsExt::custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)`（`0x0020_0000`）打开重解析点本身而不是目标，
    再用 `handle.metadata()` 检查：Windows 上句柄的 `file_type().is_symlink()` 对**任何**带 `FILE_ATTRIBUTE_REPARSE_POINT` 的文件为真，
    `is_file()` 也排除目录/链接；检查失败即拒绝。写入的是已检查的同一个句柄，预检之后被换成符号链接 / junction 不会跟随。
    为让 `metadata()` 在只追加的句柄上稳妥，Windows 分支另加了 `read(true)`。
- 句柄检查还挡住预检与打开之间被换成 FIFO/设备的情况；`O_NONBLOCK` 让 FIFO 的打开不会等读者而挂住（Linux/macOS 上 FIFO 无读者时 `open` 立即 `ENXIO`）。

**测试**
- 单测（全部在 macOS 实跑）：`opening_sources_txt_appends_to_a_plain_file`（追加不截断）、`opening_sources_txt_refuses_a_directory`（含 `record_source`）、
  `opening_sources_txt_refuses_a_link_swapped_in_after_the_precheck`（Unix：模拟预检后换成符号链接 → 拒绝，链接目标文件不动）、
  `opening_sources_txt_refuses_a_fifo_without_blocking`（Unix：mkfifo → 拒绝且不阻塞）、既有 `sources_txt_refuses_a_symlink`。
- 冒烟（`scripts/mcp-smoke.py`）：新增「`Sources.txt` 是目录 → 拒绝并回滚」；新增「已存在的 `Sources.txt` 内容保留、按顺序追加」（下载 3 次后共 3 条 `Downloaded:` 记录，原有行仍在最前）。

**未验证（如实标注）**：`cfg(windows)` 分支（`FILE_FLAG_OPEN_REPARSE_POINT` + 句柄检查 + `read(true)`）**没有在 Windows 实机编译或运行**，
按 std 文档与源码核对（`File::metadata()` 走 `GetFileInformationByHandle`，`file_type().is_symlink()` = 重解析点属性位）；
`OpenOptions::create(true).append(true).read(true)` 在 Windows 上的访问掩码是 `GENERIC_READ | FILE_APPEND_DATA`，
`OPEN_ALWAYS` 处置遇到符号链接时配合 `FILE_FLAG_OPEN_REPARSE_POINT` 打开的是链接本身。macOS 上跑到的只有平台无关的句柄检查与 Unix 路径。

## 3. issue 14 的脚本部分

**`scripts/test-flake-hunt.sh`**
- `--runs` 必须 ≥ 1：`--runs 0` / `--runs 00` / 非数字退出 2（带原因）；正向值按十进制解释（`--runs 08` = 8 轮，不再被当八进制）。
- 每轮看门狗：`--timeout SECONDS`（默认 600，须 ≥ 1），轮询 0.2 s；超时先 `pkill -TERM -P` 直接子进程再 `kill -TERM` 本进程，5 s 宽限后 `KILL`；
  该轮记 `FAILED exit=timeout (watchdog Ns) failed=[watchdog-timeout]`，计入 `failed_runs`，脚本退出码 1，部分输出同样按失败轮次保存到 `--log-dir`。
- `usage()` 改为打印脚本头部注释块（不再硬编码行号）。

**`scripts/lib/target-dir.sh` 与 `cd` 顺序**
- 顶部注释写明约定：必须在脚本 `cd "$repo"` 之后 source（目录按当前目录的 `git rev-parse --show-toplevel` 推导）。
- 16 个「先 source 后 cd」的脚本改为先 `cd "$repo" || exit 1` 再 `. "$repo/scripts/lib/target-dir.sh"`：
  `analysis-format-matrix.sh`、`analysis-real-bench.sh`、`analysis-stress.sh`、`e2e-p2.sh`、`e2e-wave3.sh`、`gates.sh`、
  `magic-evidence.sh`、`mcp-smoke.sh`、`p1-evidence.sh`、`p2-audio-evidence.sh`、`p2-integration-evidence.sh`、`package-macos.sh`、
  `playback-metrics.sh`、`smoke.sh`、`test-flake-hunt.sh`、`ui-align.sh`。`capture-window.sh`、`onscreen-capture.sh`、`package-linux.sh` 本来就是先 `cd`。
  从仓库根调用行为不变；从别的工作区 / 仓库外调用现在解析到脚本自己的仓库。

**验证（原始输出 `logs/script-checks.txt`）**
- `--runs 0` → rc=2；`--runs abc` → rc=2；`--runs 00` → rc=2；`--timeout 0` → rc=2；`--runs 08 --exe /usr/bin/true` → 8 轮 `stable` rc=0；
  `--runs 2 --exe /usr/bin/true` → rc=0；`--exe /usr/bin/false --runs 1` → `FAILED exit=1` rc=1；
  看门狗用 30 s 的挂死脚本 `--timeout 1 --runs 2` → 2 轮都在 ~1 s 后被终止，`FAILED exit=timeout`，`summary: runs=2 failed_runs=2`，
  `verdict: FLAKY (exit 1)`，rc=1，`--log-dir` 里两份部分输出（含首行输出）。
- `target-dir.sh`：从主检出目录 / 仓库外目录按新顺序 source → `tools4-8097dde8`（worktree 自己的 target）；旧顺序从主检出会得到 `editroom-rs-447f5c94`；
  从仓库根调用结果不变。静态核对：全部 source `lib/target-dir.sh` 的脚本 `cd` 行都在 source 之前。
- `shellcheck -e SC1091`：`test-flake-hunt.sh`、`mcp-smoke.sh` 与改动过的其他脚本 0 问题（`cd "$repo" || exit 1` 顺手消掉了 SC2164）。

## 4. issue 6：帧缓冲池化与流中途色域变化时重建 swscale（核实 + 处置）

**帧缓冲池化：`FramePool` 在，但稳定播放时仍有每帧整帧分配 —— 找到并修了两处**（`crates/editroom-media/src/`）
1. `engine.rs::VideoCursor::retire_buffer`：`Arc::try_unwrap(Arc::clone(frame))` 对克隆的 `Arc` 解包，引用计数至少是 2，**永远失败**，
   已放映帧的缓冲从不回池 → 每帧 `pool.take` 都新分配一块 BGRA（720p 3.5 MiB、4K 33 MiB）。改为 `retire_buffer(frame: Arc<BgraFrame>)` 按值接管再 `try_unwrap`。
2. `video.rs::VideoDecoder::next_frame_into`：每帧 `shown = Some(converted.clone())` 深拷贝一整帧（播放路径上每帧一次整帧分配 + 拷贝）。`shown` 改存
   `Arc<BgraFrame>`，`next_frame_into` 返回 `Arc<BgraFrame>`（引擎本来就把它包进 `Arc` 推进队列），`shown` 与播放器共享同一分配。
   `decode_ahead` 里「跳过已过时帧」的分支与 `rebuild()` 的回收见 §10（评审 P2-1）：第一版这里写「`shown` 可能仍持有它」不准确——`shown` 总是持有刚解出的那一帧，跳过与 `rebuild` 时缓冲其实回不了池，已在评审修复里改掉。公开 API（`VideoDecoder::next_frame` / `frame_at`、`Player`、`PlayerStats`）不变。
- **断言/证明**：`pool.rs` 单测 `steady_playback_allocates_no_frame_buffers`：测试二进制装计数式 `#[global_allocator]`，统计 `>= 1 MiB` 的 Rust 堆分配；
  1280×720@30 片源自带（1280×720 的 BGRA 帧 3.5 MiB）播放：预热 1.5 s 后计数 ≥ 1（证明计数看得到帧缓冲），随后 1 s 窗口内显示 ≥ 25 帧，
  且大分配必须为 **0**。
  **修前/修后**（见 §6 的 `tests` 日志）：修前 FAILED（`N allocations >= 1 MiB during one second of steady playback`），修后 ok。
- 说明：C 侧（libavcodec 的 `av_frame_alloc` 与解码器帧缓冲）走 malloc，不在计数内；每帧仍有一次 `Arc::new` 的小分配；
  暂停拖动（`decode_exact_frame` → `VideoDecoder::frame_at`）仍是每步一次整帧分配，不属于「稳定播放」。

**流中途色域 / 尺寸变化时重建 swscale：已存在，不缺**
- 依据：`video.rs::convert` 用 `ScalerKey { format, width, height, space, full_range, out_width, out_height }`（帧的 `color_space()`/`color_range()`
  为 Unspecified 时回退到流级描述），键变化就重建 `scaling::Context` 并调用 `set_colorspace_details`（`sws_setColorspaceDetails` 设矩阵与范围）。
- 补了测试（之前没有）：
  - `a_mid_stream_colour_change_rebuilds_the_scaler`：ffmpeg 生成两段纯红（各带自己的 SPS）、第一段 `-colorspace bt709`、第二段 `-colorspace smpte170m`，
    `-f concat -c copy` 拼接（不打乱码流）；断言 60 帧、第 0 帧重建 1 次、段内不再重建、第 30 帧重建到 2（用 `#[cfg(test)]` 的重建计数），
    且两段都解出源红（每帧平均 RGB：R ≥ 248、G ≤ 4、B ≤ 4）。
  - `a_mid_stream_size_change_rebuilds_the_scaler`：64×64 → 96×64 的 stream-copy concat；断言前 30 帧 64×64、后 30 帧 96×64、第 30 帧重建到 2。
  - 敏感性核对：临时把重建条件改成「永不重建」后，第二段的颜色偏离源红（数字见 §6 日志）——测试会变红。

## 5. 文档回填（issue 1 / 2）
- `spikes/a-video-to-gpui/README.md`：新增「解锁会话补测：上屏（2026-12-19）」（10 个 live 行的 run_all 原表 + `RESULT_JSON` 明细表 + 读数），
  锁屏离屏表原样保留并注明这是锁屏轮次；「先说结论」「测的是什么」「没测到的」同步指向补测与剩余未验证项。
- `spikes/b-audio-sync/README.md`：新增「解锁会话补测：live（2026-12-19）」（live 行 + 读数：mean +4.02 ms ≈ 4.17 ms 设计 lead，p95 4.14，max 9.39，drift −0.12；
  设备是 ToDesk Virtual Audio，非内置扬声器），锁屏表原样保留。
- `docs/ARCHITECTURE.md`：§5 新增「上屏（2026-12-19 解锁会话补测）」表与口径说明（锁屏表标为锁屏轮次的离屏数字）；§9 U1 更新为已补测并列出剩余未验证项；U2/U3 不动。
- **数字核对**：`docs/evidence/p2/wave4-tools/check-spike-tables.py` 从日志（`run_all.out.txt` 的 `RESULT_ROW`、整份日志的 `RESULT_JSON`）逐项核对
  两个 README 的锁屏表、解锁表、明细表和 `ARCHITECTURE.md` §5 表；输出 `spike tables: all rows match the logs`（rc=0，见 `logs/check-spike-tables.txt`）。
- 状态建议见 `docs/evidence/p2/wave4-tools/FULL-PARITY-NOTES.md`。

## 6. 自检命令与退出码（原始输出在 `logs/`）

都在 worktree `.worktrees/tools4` 里跑，`CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/tools4-8097dde8`（worktree 自己的 target），
cargo 一律 `-j 2`；第一次构建与 `cargo test` / clippy 都先取 `/Volumes/DataExt/tmp/wave3-heavy.lock`、用完 `rmdir`。

| 命令 | 退出码 | 日志 |
| --- | ---: | --- |
| `cargo fmt --all -- --check` | 0 | `logs/selfcheck-index.log` |
| `scripts/api-snapshot.sh --check` | 0（评审 P2-1 之后快照多一行 `pub(crate) fn forget_shown(&mut self)`，已用 `scripts/api-snapshot.sh` 重新生成并提交；此前没有新增/改动公开项） | `logs/selfcheck-index.log` |
| `python3 scripts/dup-ledger.py --check` | 0（`no unlisted duplicates, 1 ledger row(s) valid`） | `logs/selfcheck-index.log` |
| `python3 scripts/dup-ledger.py --selftest` | 0（`selftest ok`） | `logs/selfcheck-index.log` |
| `cargo clippy -p editroom-mcp --all-targets -j 2 -- -D warnings` | 0 | `logs/clippy-mcp.log` |
| `cargo clippy -p editroom-media --all-targets -j 2 -- -D warnings` | 0 | `logs/clippy-media.log` |
| `cargo test -p editroom-mcp -j 2` | 0（70 lib + 1 flow + 9 http + 4 stdio 通过） | `logs/tests-mcp-all.log` |
| `cargo test -p editroom-media -j 2` | 0（38 lib + 13 audio + 10 decode + 7 player + 5 probe 通过；perf 4 ignored；评审修复后重跑） | `logs/tests-media-all-rerun.log` |
| `MCP_SMOKE_LOG=docs/evidence/p2/wave4-tools/logs/mcp-smoke.log scripts/mcp-smoke.sh` | 0（`MCP SMOKE OK: 341 checks passed`；main 的 `docs/evidence/p2/mcp/mcp.log` 是 336 条，新增 5 条） | `logs/mcp-smoke.log` |
| `scripts/test-flake-hunt.sh` 各负向/正向/看门狗用例 + `target-dir.sh` 顺序 + shellcheck | 见日志 | `logs/script-checks.txt` |
| `python3 docs/evidence/p2/wave4-tools/check-spike-tables.py` | 0（`spike tables: all rows match the logs`） | `logs/check-spike-tables.txt` |

修前/修后的直接证据：
- 帧分配：把两处修复临时还原后 `steady_playback_allocates_no_frame_buffers` **FAILED**：
  `60 allocations >= 1 MiB during one second of steady playback`（每帧 2 次：`pool` 未命中 + `shown` 深拷贝）→ 还原修复后 **ok**（0 次）。日志 `logs/tests-media-lib-before-fix.log`、`logs/tests-media-lib.log`。
- swscale 重建敏感性：临时把重建条件改成「建过就不再重建」后 `a_mid_stream_colour_change_rebuilds_the_scaler` **FAILED**
  （`rebuilt for the second segment's matrix: left 1, right 2`）；再单独量了颜色：不重建时第二段平均 RGB 是 (255, 24, 0)，重建后是 (252, 0, 0) ≈ 源红
  （日志 `logs/tests-media-video-no-rebuild.log`、`logs/tests-media-video-no-rebuild-colours.log`）。

**一次偶发记录（如实）**：`cargo test -p editroom-media -j 2` 其中一次在整机 load 13 时
`tests/player.rs::playing_across_a_boundary_does_not_gap` 失败（`late slots 3 (shown 42)`，断言 `frames_late <= 2`）；
重跑整套通过，单独连跑该用例 3 次也通过。这是既有的时序敏感断言（1.5 s 内迟到槽数），不是本次改动引入；没有改它（不在清单内），在此记下供 Leader 参考。

## 7. Flake hunt（新加的测试所在的两个测试二进制）

`scripts/test-flake-hunt.sh --runs 100 --exe <二进制>`，整个二进制按默认线程数并行跑，统计失败运行数：

| 二进制 | 次数 | 失败运行 | 日志 |
| --- | ---: | ---: | --- |
| `editroom-media` 单测二进制（评审修复后重跑：38 个测试，含 `pool::tests::steady_playback_allocates_no_frame_buffers`、`pool::tests::seeking_past_a_long_gop_recycles_the_skipped_frames`、两个 scaler 重建测试） | 100 | **0** | `logs/flake-hunt-media-lib-x100.log` |
| `editroom-mcp` 单测二进制（70 个测试，含 11 个新的/改动的 download 测试；评审修复前的代码，之后 download.rs 未变、`cargo test -p editroom-mcp` 重跑 70 项通过） | 100 | **0** | `logs/flake-hunt-mcp-lib-x100.log` |

（跑的时候机器 load 12–15，别的路线在编译；两个新测试都不读进程级可变状态（分配计数只在 `editroom-media` 单测二进制里，其它单测不分配 ≥ 1 MiB），
不依赖「刚释放的端口保持关闭」（测试服务器 listener 整个测试期间持有），夹具目录按 pid+时间唯一或按名字原子发布。）

## 8. 未完成 / 未验证 / 风险

- **Windows 分支未实机验证**（§2）：`cfg(windows)` 的 `FILE_FLAG_OPEN_REPARSE_POINT` + 句柄检查没有在 Windows 上编译/运行过；macOS 上验证的是与之共用的句柄检查与 Unix 路径。
- **真实公网 https 下载未测**（与之前一样，本机只有回环测试服务器）；TLS 的 SNI/证书校验走 ureq 未改的路径，没有 TLS 测试服务器。
- **DNS 解析没有超时**（改动前也如此；ureq 对解析不做截止）。
- **issue 6 余项**：暂停拖动（`decode_exact_frame` → `frame_at`）仍是每步一次整帧分配，不在「稳定播放」验收内；每帧仍有 `Arc::new` 小分配；
  `decode_exact_frame` 每次暂停 seek 都会重新 `VideoDecoder::open`（既有行为，性能点，未改）。播放中 seek 的跳过帧与 `rebuild()` 已回收（§10 P2-1）。
- **issue 14 的另一项**（`probe_addresses` 做成可注入）不在路线 D 任务内，仍待办。
- **`playing_across_a_boundary_does_not_gap` 在高负载下偶发**（§6）：既有测试，未改。
- 没有跑 workspace 级 `scripts/gates.sh` / `scripts/smoke.sh`（按任务分工由 Leader 合并前在 `main` 上跑；本路线只改了 `editroom-mcp`、`editroom-media` 与脚本/文档，两包的 clippy 与测试已全绿）。

## 9. 改动文件

- 代码：`crates/editroom-mcp/src/{download.rs}`（+ 自己的测试）、`crates/editroom-media/src/{engine.rs,pool.rs,video.rs}`（+ 自己的测试）。
  `engine.rs` 只动了 `VideoCursor` 的帧缓冲回收（`download_media`/`Sources.txt` 所在的 `editroom-mcp/src/engine.rs` 没改）。
- 脚本：`scripts/test-flake-hunt.sh`、`scripts/lib/target-dir.sh`、`scripts/mcp-smoke.py`（download 用例）、`scripts/mcp-smoke.sh` 与另外 15 个脚本（只改 `cd` 与 source 的顺序）。
- 文档：`spikes/a-video-to-gpui/README.md`、`spikes/b-audio-sync/README.md`、`docs/ARCHITECTURE.md`（§5/§9）。
- 证据：`docs/evidence/p2/wave4-tools/`（`REPORT.md`、`FULL-PARITY-NOTES.md`、`check-spike-tables.py`、`logs/`）。

## 10. 独立评审（ACCEPT WITH CHANGES）的修复（2026-12-19 追加）

评审结论 ACCEPT WITH CHANGES，无 P0/P1，4 条 P2（完整评审 `/Volumes/DataExt/tmp/review-wave4-tools4.md`）。逐条：

- **P2-1（seek 跳过帧的缓冲回不了池 —— 本次修复引入的小回退）**：
  - 原因：`next_frame_into` 总把刚解出的帧同时放进 `shown`，所以 `decode_ahead` 跳过分支里 `Arc::try_unwrap` **永远失败**（长 GOP 上每次 seek 到非关键帧，从关键帧到目标之间每帧都新分配一块整帧缓冲）；`rebuild()` 又先 `flush_queue()` 再丢解码器，队列里最新那一帧同样因 `shown` 回不了池。
  - 修法：`video.rs` 加 `pub(crate) fn forget_shown(&mut self)`；`engine.rs` 跳过分支在 `try_unwrap` 前调用它；`rebuild()` 改为先 `self.current = None; self.upcoming = None;` 再 `flush_queue()`。
  - 断言：新单测 `seeking_past_a_long_gop_recycles_the_skipped_frames`（单关键帧的 5 s、1280×720@30 片源，播放中 seek 到 3.5 s → 解码器从第 0 帧解起、跳过约 105 帧；预热 0.8 s 后 1.2 s 窗口内统计 `>= 1 MiB` 的 Rust 分配，断言 `<= 8`，并断言位置与已发布帧到了目标附近）。
    **修前（临时还原两处）109 次 → FAILED**（`logs/tests-media-lib-seek-before-fix.log`）；**修后 4 次**（只是 seek 后队列补满的常量；与 GOP 长度无关）。
  - 措辞：`REPORT.md` §4 与 `FULL-PARITY-NOTES.md` 改为如实描述（见上面 §4 的更正句，以及 `FULL-PARITY-NOTES.md` issue 6 第 1 条的补充）。
- **P2-2（`steady_playback_allocates_no_frame_buffers` 静默跳过 + 时序断言）**：`pool.rs` 的夹具改为 `clip_with_gop`：缺 `CARGO_TARGET_DIR`、`create_dir_all` 失败、编码失败都会 `eprintln!("skipping: ...")`（不再静默 return，与 `video.rs::ffmpeg_and_dir` 一致）；帧数下限改为按窗口实际经过时间折算（30 fps 的 60% ≈ 1 s 窗口 18 帧）。
- **P2-3（`docs/ARCHITECTURE.md` §5「同一天」）**：改为「同一台机器、2026-12-19 凌晨的解锁会话（与 Spike B 同一轮；上表是 2026-12-18 的锁屏轮次）」。
- **P2-4（`scripts/test-flake-hunt.sh` 缺值参数与 `--timeout` 溢出）**：所有带值的选项缺值时打印 `… needs a value` 并走 `usage`（rc=2，不再 `$2: unbound variable` rc=1）；`--timeout` 上限 604800 s，且先按长度判断再进算术（`--timeout 99999999999999999999` → rc=2，不再溢出回绕）。用例见 `logs/script-checks.txt`。

评审修复后的复跑（命令与退出码）：`cargo fmt --all -- --check` 0（`docs/api/PUBLIC-API.md` 因新增的 `pub(crate) fn forget_shown` 重新生成并提交）；`cargo clippy -p editroom-media --all-targets -j 2 -- -D warnings` 0；`cargo clippy -p editroom-mcp --all-targets -j 2 -- -D warnings` 0；
`cargo test -p editroom-media -j 2` 0（38 lib + 13 + 10 + 7 + 5）；`cargo test -p editroom-mcp -j 2` 0（70 + 1 + 9 + 4）；`scripts/api-snapshot.sh --check` 0；`python3 scripts/dup-ledger.py --check` 0；
`python3 docs/evidence/p2/wave4-tools/check-spike-tables.py` 0；`scripts/mcp-smoke.sh` 0（341 checks）；`scripts/test-flake-hunt.sh --runs 100` 对 `editroom-media` 单测二进制 ****0 失败**（100 轮 × 38 个测试）**（日志 `logs/flake-hunt-media-lib-x100.log`）。
