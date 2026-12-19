# Flake hunt：`editroom-app` 单测里的并行竞态（P2）

**一句话**：两条 flaky 测试都在 `editroom-app` 的单测二进制里。预览缓存那条的根因是 Leader 的假设 1（进程级计数器被别的测试起的
preview worker 线程 +1），已用诊断构建直接证实；provider check 那条依赖「刚释放的端口现在连不上」，Leader 的假设 2
（并行测试的 `bind(0)` 拿到刚释放的端口）**在本机 macOS 上被实测推翻**（内核顺序分配，释放的端口要绕完 16 384 个才再出现），
真实触发源未定位，但写法本身不可靠。两处修复都不动生产行为、不用 sleep/重试/放宽断言：
计数器改 thread-local；closed 端点改用临时端口范围之外、bind 验证过的端口。
数字：修前 app 二进制 14/100 次失败；修后 **300/300 通过**；其它 50 个测试二进制修前各 20 次、修后各 50 次全绿（§3、§6）。

- 分支 `fix/test-flakes`（worktree `.worktrees/flakefix`），基线 `main` 8801d6f。
- 机器：macOS（Darwin 27.2.0，10 核，16 GiB）；会话状态与门禁无关（全部离屏、不开窗）。
- 修前/修后的数字都来自同一台机器、同一天、同一组命令（§3、§6），口径一致：
  **整个测试二进制**按 `cargo test` 的默认线程数（=CPU 核数）跑 N 次，统计失败的运行数与失败用例名。
  单独循环跑一个用例不算（Leader 已验证 300 次 0 失败——竞态只在同二进制其它并行测试干扰时出现）。

## 1. 现象

`scripts/gates.sh` 的 test 门禁在 `main` 8801d6f 变红：`cargo test -p editroom-app --bin editroom-app` 76 passed / 1 failed，
代码与上一次门禁全绿的提交完全相同（只改了文档）。两次失败分别是：

1. `backend::preview_worker::tests::compose_reuses_the_cached_render_for_one_revision_and_rebuilds_on_a_new_one`
   （`crates/editroom-app/src/backend/preview_worker.rs:425` / `:431`，断言 `left: 2 right: 1` 或 `left: 3 right: 2`）；
2. `backend::editor::wave1::tests::run_provider_check_validates_configuration_and_probes_local_endpoints`
   （`crates/editroom-app/src/backend/editor/wave1.rs:2185`）：
   `called Result::unwrap_err() on an Ok value: "openai-compat: local endpoint http://127.0.0.1:57811/v1 reachable in 0 ms"`。

## 2. 复现脚本

`scripts/test-flake-hunt.sh`：对一个**已编译**的测试可执行文件循环 N 次，统计失败次数与失败用例名；
退出码在有失败时非 0（门禁命令不接管道，先读退出码再看输出）。

```bash
scripts/test-flake-hunt.sh --list --workspace                       # 列出全部测试可执行文件
scripts/test-flake-hunt.sh --runs 100 --exe "$T/editroom_app-xxxx" --log before.summary --log-dir before-failures/
scripts/test-flake-hunt.sh --runs 100 -p editroom-app --bin editroom-app   # 等价：先 --no-run 构建再循环
```

构建产物只落外盘：脚本与 `scripts/gates.sh` 一样 source `scripts/lib/target-dir.sh`，用的是本 worktree 自己的
`CARGO_TARGET_DIR`（`/Volumes/DataExt/tmp/cargo-targets/flakefix-3de71559`）。
（跑完所有验证之后只给脚本补了一处 shellcheck 建议的 `cd "$repo" || exit 1`，逻辑不变。）**脚本版本口径**（评审更正）：修前、诊断与修前普查的日志来自更早一版脚本（表头是 `threads=default`），
只有 `after-app-300` 与 `census-after-x50` 用的是入库版本（表头 `extra-args=[…]`）；修后数字对应入库版本。

## 3. 修前数字（`main` 8801d6f）

二进制来自 `cargo test --workspace --no-run -j 2`（`build-no-run.log`，EXIT=0，51 个测试可执行文件）；修前副本保存在外盘
`/Volumes/DataExt/tmp/cargo-targets/flakefix-3de71559/flake-hunt/before/`（app 二进制 sha256 前缀 `5848ddca50b68b85`）。

| 对象 | 次数 | 失败运行 | 失败用例（运行次数） | 日志 |
| --- | ---: | ---: | --- | --- |
| `editroom-app` 单测二进制（77 个测试并行） | 100 | **14** | `backend::preview_worker::tests::compose_reuses_the_cached_render_for_one_revision_and_rebuilds_on_a_new_one`（14） | `before-app-100.log`、`before-app-100-failures/run-*.log`（每个失败运行的完整输出） |
| 同一 app 二进制 + 诊断打印（§4.1） | 100 | 29 | 同上（29） | `diag-app-100.log`、`diag-app-100-failures/` |
| 同一诊断二进制 `--nocapture` | 40 | 24 | 同上（24） | `diag-app-40-nocapture.log`、`diag-thread-evidence.txt` |
| 其它 50 个测试二进制（flake 普查，各 20 次） | 20 × 50 = 1000 | **0** | — | `census-before-x20.log`/`.summary`（50 行，49 行 `failed_runs=0 | stable`；`integration` 那一行是 `exit=2`：复现脚本在运行中被我改写，那次 bash 实例读到错位字节而崩溃，用修好的脚本重跑 20 次为 0 失败，见 `census-before-x20-integration-rerun.log`；二进制本身未变）。日志末行 `binaries=0` 是 scratch 统计列写错，实际 50 个二进制 |

失败点两种都有：`preview_worker.rs:425`（帧 a→b 之间被 +1：9 次 `left: 2 right: 1`）与 `:431`（第二帧之后、第二次断言之前被 +1：5 次 `left: 3 right: 2`）。
provider check 的那条在修前 100 次里**没有**出现（概率低；Leader 在门禁里见过一次）。

## 4. 根因

### 4.1 预览缓存计数（假设 1：**确认**）

`preview_worker.rs` 的 `CACHED_RENDER_BUILDS` 是进程级 `static AtomicUsize`，`compose()` 每次重建缓存渲染就 `fetch_add(1)`；
测试读的是「全局计数差」。而 `compose()` 还有一条调用链在**别的线程**上跑：

- `EditorBackend::refresh()`（`backend/editor.rs:1192`）→ `wave1::composed_preview()`（`wave1.rs:488`）：
  工程只要满足 `project_needs_compositing`（有 transform/blend/文字/转场/调色…）就 `PreviewWorker::new()` 起一个
  `editroom-preview-compose` 线程并 `submit` 一帧（`wave1.rs:519`、`:599`）；
- 线程里调 `compose()`（`preview_worker.rs:97`）→ 同一个进程级计数器 +1。

同二进制里恰好有这样的测试：例如 `inspector_text_transform_and_blend_actions_go_through_the_editor_setters`
（`editor.rs:2605`）对片段 `SetTransformScale(1.5)` 之后调用 `snapshot()`（→ `refresh()`），其它 inspector/move-plan/sticky-trim
测试同理。它们与缓存测试并行跑时，缓存测试在 `before` 读数与断言之间被别的线程 +1 → `left: 2 right: 1` / `left: 3 right: 2`。

**直接证据**（临时诊断构建，不入库：main 版 `preview_worker.rs` + 每次 `fetch_add` 打印线程名/计数，测试在读数点也打印；
补丁见 `diag-preview_worker.diff`，二进制副本在外盘 `flake-hunt/diag/editroom_app-diag`，sha256 前缀 `f1556477d2802b8e`，失败运行的完整输出见 §8）：

- 诊断二进制循环 100 次（`diag-app-100.log`）：**29 次失败，全部是这个测试**
  （`diag-app-100.summary` 是旧版脚本生成的，只提取到 28 个名字；按 29 个失败日志逐一核对，全部是该测试）。失败运行的完整输出在本目录 `diag-app-100-failures/`：
  每一个都是测试线程自己只做了 **1 次** build（`build #1 on thread Some("backend::preview_worker::tests::compose_reuses_…")`），
  但读数时计数已 +2——多出来的 +1 只能来自另一条线程上的 `compose()`。
  （worker 线程的打印在这一轮看不到：`std` 会把 libtest 的输出捕获继承给测试里 spawn 的线程，测试通过时整段丢弃。）
- 同一诊断二进制加 `--nocapture` 再循环 40 次：24 次失败，全部是这个测试；这次 worker 线程的打印直接落在流里，
  `diag-thread-evidence.txt` 是前三个失败运行的摘要，例如 run-00001：
  `build #1 on thread Some("editroom-preview-compose")`（别的测试的 worker）→ 测试自己 `before=1`、`build #2`（测试线程）→
  `test after frame a: 2` → **`build #3 on thread Some("editroom-preview-compose") id=ThreadId(77)`** → `test after frame b: 3` → 断言 `left: 2 right: 1`。
- 失败点分布：`preview_worker.rs:425`（帧 a→b 之间被 +1，`left: 2 right: 1`）与 `:431`（b 之后、第二次断言之前被 +1，`left: 3 right: 2`）两类都有，
  与「任意时刻可能被 +1」一致。

### 4.2 provider check 的「已释放端口」（假设 2：**在本机 macOS 上被推翻，但测试写法本身仍然不可靠**）

main 版测试：`bind("127.0.0.1:0")` → 探测「可达」→ `drop(listener)` → 断言同端口「连不上」。Leader 的假设是同二进制里别的测试
`bind("127.0.0.1:0")` 恰好拿到刚释放的端口。实测这台 Mac 上**不会**这样发生：

- `sysctl net.inet.ip.portrange.first/last` = 49152–65535；内核对 `bind(0)` 的分配是**顺序 +1**、跨进程共用一个游标
  （Python 40 次连续 bind 得 60054…60093；Rust `TcpListener::bind("127.0.0.1:0")` 12 次得 53546…53557；
  进程 A/B/A 交错 bind 得 50704–50712 连续；没有 randomized 开关）。一个刚释放的端口只有游标绕完整个范围
  （约 16 384 次分配）之后才会再被 `bind(0)` 发出——`port-reuse-demo.py` 里释放后紧接着的 `bind(0)`（2 000 轮 + 20 000 轮）没有一次拿到它，
  单独测得要再 bind 16 347 次才回到该端口。
- 复刻测试时序的 std-only 程序 `port_race.rs`（`bind(0)`→探测→drop→再探测，同时 4 个线程共做 74 184 次 `bind(0)`）：
  3 000 轮里「drop 后仍可达」**0** 次。
- 一次 app 测试运行期间系统游标只前进约 28（运行前后各 bind 一次读数：50713 → 50741）。
- app 测试二进制里会 bind 端口的只有这两个探测测试自己（全仓 `TcpListener|UdpSocket::bind|TcpStream::connect` 检索见 §9）。

所以 Leader 观察到的那次 `reachable in 0 ms`（端口 57811）**不能**由「并行测试的 `bind(0)` 抢到端口」解释；
剩下的候选解释有「同一瞬间机器上别的进程恰好显式绑定了这个端口」和「拦截型代理 / 网络扩展（TUN 增强模式、
企业安全 Agent）对 loopback connect 代答」——后者会让任何 closed 端口都「可达」（本机常驻若干固定监听在该范围内的服务：Feishu 56928、
Code Helper 50541、Antigravity 52415/51816、language server 51821/51822、GitHub Copilot 54760、limactl 54335…），
这个触发源无法复现、也无法证明。**但**测试断言的是「刚释放的端口现在连不上」——这是内核没有承诺的事：
Linux 的临时端口分配带随机起点（`inet_csk_find_open_port`，未在本机实测），别的测试 `bind(0)` 拿到刚释放端口的概率非零；
即使在这台 Mac 上也只是「顺序分配」这个实现细节让它碰巧成立。修复按「closed 端点必须确定性得到」处理（§5.2），
不再依赖任何已释放端口。

## 5. 修复

**写前检索 / 复用结论**：既有测试里的 `TcpListener::bind("127.0.0.1:0")`（`crates/editroom-magic/src/http.rs:451/511/615`、
`crates/editroom-mcp/src/download.rs:671`、`crates/editroom-analysis/tests/tagger_provider.rs:143`）都是把 listener 交给服务线程持有，
提供的是「打开的端口」，没有现成的「确定性关闭的地址」可复用；仓库里也没有既有的测试二进制循环脚本，故新增 `scripts/test-flake-hunt.sh`。

### 5.1 预览缓存：计数器改为 thread-local（只动 `#[cfg(test)]` 代码）

`CACHED_RENDER_BUILDS` 从 `static AtomicUsize` 改为 `thread_local! { static …: Cell<usize> }`，`compose()` 里的 +1 与测试里的读数都改成
`.with(...)`。测试仍然证明「同一 revision 第二帧不重建（差 1）、换 revision 重建一次（差 2）」，只是只数**本线程**的 build；
并行测试在 `editroom-preview-compose` 线程上的 build 计在它们自己的线程上，不再串进来。

为什么选它：三个候选里它对生产代码零侵入——计数器本来就是 `#[cfg(test)]` 的测试仪表，生产路径一行不变；
`compose` 返回 `built: bool` / `CachedRender` 加 generation 要改生产签名或结构体，注入计数器要改 `compose` 的参数列表。

### 5.2 provider check：closed 端点确定性得到，生产代码零改动

两个测试里「closed 地址」都改为测试助手 `closed_loopback_addr()`：

- 端口取自 **1024..=31023**，低于三个平台默认临时端口范围的下界（macOS/Windows 49152–65535，Linux 32768–60999），
  所以任何并行测试的 `bind("127.0.0.1:0")` 都不可能被分到它；
- 候选先 `TcpListener::bind` 一次验证空闲（开发机上常驻服务占着就换下一个，pid 做起点散列），验证后释放再探测；
- 两个探测测试在调度里相邻、几乎同时起跑，所以 `closed_loopback_addr()` **每次调用的候选集互不相交**
  （调用序号 × 64 个候选，步长 7919 与 30000 互质，是 Z_30000 上的置换片段）：否则一个测试对自己「closed」端口的 connect
  可能恰好落进另一个测试对同一端口的验证 bind 窗口（微秒级）而被当成可达——这是复查时发现并修掉的**自己引入的**竞态；
- 「可达」一侧的 listener 整个测试期间保持绑定（被占着的端口不会被分给别的测试）。

为什么不再像 Leader 建议的那样把探测函数做成可注入：有了确定性的 closed 地址之后，`run_provider_check` 的测试可以继续走
**真实**端到端路径（URL 解析 → `connect_timeout` → 报错文案），覆盖反而比假 probe 多；注入需要改生产函数签名。
两条性质都保留且加强：closed 时断言错误里有 `connectivity error` **且包含该地址**；`probe_addresses` 对 closed 地址的 Err 也断言包含地址。

为什么不用 `127.0.0.2` 之类的「另一个 loopback 地址」：这台 Mac 上 `connect 127.0.0.2:<port>` 不被拒绝而是挂到客户端超时
（`port-allocation.txt`：502 ms），会让测试变慢且走的不是「connection refused」路径。

## 6. 修后数字（`fix/test-flakes` 的最终二进制，sha256 前缀 `0e7f7d56b00f8941`）

其它 50 个测试二进制与修前**逐字节相同**（sha256 全部一致，只有 app 二进制不同），所以普查既覆盖修前也覆盖修后。
口径与 §3 相同：app ×300 **单独**跑（期间没有编译或别的测试，与修前 ×100 一致）；普查期间也没有其它重负载。
**构建口径**（评审补充）：修前二进制来自 workspace 级 `cargo test --workspace --no-run`，修后二进制来自 `cargo test -p editroom-app`
（与 `scripts/gates.sh` test 门禁在 `main` 上的包级口径相同），两者 sha256 / 体积不可直接比较；结论依据是同一断言、同一行号。
整文件 sha256 受构建非确定性影响（重编即变），只用于标识证据文件。

全部日志在 `docs/evidence/p2/flake-hunt/`，原始输出未改动；复现命令即 §2 的脚本调用（`--runs`、`--exe` 见各日志首行）。

| 对象 | 次数 | 失败运行 | 失败用例 | 日志 |
| --- | ---: | ---: | --- | --- |
| `editroom-app` 单测二进制（77 个测试并行） | 300 | **0** | — | `after-app-300.log`、`after-app-300.summary`（12:14:24–12:28:49；没有失败运行，所以没有 `after-app-300-failures/`） |
| 其它 50 个测试二进制 + 新的 app 二进制再跑一遍（各 50 次；`census.sh` 按 `after/executables.txt` 遍历，列表里含 app，所以 app 合计 **350** 次） | 51 × 50 = 2550 | **0** | — | `census-after-x50.log`/`.summary`（12:28:49–13:08:18；51 行全部 `failed_runs=0 \| stable`） |

## 7. 门禁（本 worktree，修复后；逐条先读退出码，日志 `gate-*.log`、汇总 `gates.log`）

| 命令 | 退出码 |
| --- | ---: |
| `cargo fmt --all -- --check` | 0 |
| `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings` | 0 |
| `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` | 0 |
| `scripts/api-snapshot.sh --check` | 0 |
| `python3 scripts/dup-ledger.py --check` | 0 |
| `python3 scripts/dup-ledger.py --selftest` | 0（`selftest ok`，`gate-dup-selftest.log`） |
| `cargo test -p editroom-app --bin editroom-app --no-run -j 2`（修复后二进制，sha256 前缀 `0e7f7d56b00f8941`） | 0 |
| 同上，在只含缓存修复的提交 `54f3f26` 的源码状态上（`wave1.rs` 临时回到 main 版） | 0（`build-commit-cache-only.log`；证明每个提交可构建） |

第一次 clippy 报 `unused_doc_comments`（`thread_local!` 宏调用上不能挂 `///` 文档注释），改成普通 `//` 注释后重跑为 0。
`scripts/smoke.sh` 与全 workspace 的 `cargo test`/`gates.sh` 由 Leader 合并前在 `main` 上跑（本分支只改测试与 `#[cfg(test)]` 代码）。

## 8. 文件索引（本目录）

| 文件 | 内容 |
| --- | --- |
| `build-no-run.log` | 修前 `cargo test --workspace --no-run -j 2`（51 个测试可执行文件，EXIT=0） |
| `before-app-100.log` / `.summary` / `before-app-100-failures/run-*.log` | 修前 app 二进制 ×100；每个失败运行的完整输出（含 panic 与 `left/right`） |
| `diag-app-100.log` / `.summary` / `diag-app-100-failures/` | 诊断二进制（main + 线程打印）×100 |
| `diag-app-40-nocapture.log`、`diag-thread-evidence.txt`、`diag-preview_worker.diff` | 诊断二进制 `--nocapture` ×40；三个失败运行的线程行摘要；诊断补丁（相对 main） |
| `census-before-x20.log` / `.summary`、`census-before-x20-integration-rerun.log` | 修前其它 50 个二进制各 ×20（`integration` 的重跑单独一份，见 §3） |
| `port-reuse-demo.py` / `.txt`、`port-race.rs`、`port-allocation.txt` | §4.2 的端口分配实测：脚本与逐条原始输出 |
| `gate-*.log`、`gates.log`、`build-after.log` | §7 门禁日志与退出码 |
| `after-app-300.log` / `.summary` / `after-app-300-failures/`（有失败才有文件） | 修后 app 二进制 ×300 |
| `census-after-x50.log` / `.summary` | 修后其它 50 个二进制各 ×50 |

外盘（不入库）：修前/修后/诊断二进制副本与完整失败输出在 `/Volumes/DataExt/tmp/cargo-targets/flakefix-3de71559/flake-hunt/{before,after,diag}/`，
以及 scratch 驱动脚本 `census.sh`、`after-driver.sh`、`port_race`、`seq`。

## 9. 同类模式排查（检索命令与结论）

在仓库根执行（`crates spikes` 下所有 `.rs`）：

```bash
# (a) 进程级 static：原子计数 / OnceLock / LazyLock / Mutex
grep -rn --include=*.rs -E '^\s*(pub(\([a-z]+\))? )?static [A-Za-z_]+ *: *(std::sync::atomic::|Atomic|std::sync::(Mutex|OnceLock|LazyLock|OnceCell)|LazyLock|OnceLock|OnceCell|Mutex<|lazy_static)' crates spikes
grep -rn --include=*.rs -E 'lazy_static!|LazyLock|OnceLock|OnceCell|once_cell' crates spikes
# (b) 端口：bind(:0) 后 drop 再断言端口关闭
grep -rn --include=*.rs -E 'TcpListener|UdpSocket::bind|TcpStream::connect' crates spikes
# (c) 测试改进程级 env / cwd
grep -rn --include=*.rs -E 'std::env::set_var|env::set_var|remove_var\(|set_current_dir\(' crates spikes
# (d) 共享固定路径夹具
grep -rn --include=*.rs -E 'temp_dir\(\)\.join\("[^"]+"\)|CARGO_TARGET_DIR' crates
# (d) 的子目录名是否每个测试唯一
grep -n 'fixture("' crates/editroom-app/src/backend/editor.rs | sed -E 's/.*fixture\("([^"]+)"\).*/\1/' | sort | uniq -c
```

| 模式 | 命中 | 结论 |
| --- | --- | --- |
| 测试读取进程级 static/计数 | (a) 31 处 | 其余全是：唯一名/临时路径的序号生成器（`*_COUNTER`/`NEXT`，测试不断言其值）；按值键控的缓存（`SourceColor::bake` 的 `baked_cache()`，测试只断言 `contains_key`，别的测试只会往里加）；`Settings::current()` 单例（`editroom-settings` 的测试只断言身份/路径，env 覆盖走子进程）。只有 `CACHED_RENDER_BUILDS` 被测试当成进程级差值读——已修。 |
| `bind(:0)` 后 drop 再断言端口关闭 | (b) `bind("127.0.0.1:0")` 8 处 | `wave1.rs` 3 处（其中 2 处释放后断言关闭——已修）；`editroom-analysis/tests/tagger_provider.rs:143`、`editroom-mcp/src/download.rs:671`、`editroom-magic/src/provider.rs:942`、`editroom-magic/src/http.rs:451/511/615` 都是 listener 搬进服务线程持有到测试结束、不断言关闭；`editroom-mcp` 的 `start_server()`（`tests/http.rs:16`）用 `port: 0` 起服务并持有，`server.rs:97` 绑的是配置端口。 |
| 测试改进程级 env / cwd | (c) 0 处 | env 覆盖只对子进程 `.env()` 设置。 |
| 共享固定路径夹具 | (d) 各测试二进制的 scratch 根目录固定（`<CARGO_TARGET_DIR>/<crate>-tests/<name>`） | 子目录名每个测试唯一（`fixture("inspector-apply")`×1…、`scratch_dir("cli-chain")`×1、`export-overwrite`×1 等，`uniq -c` 核对）；同一二进制内并行测试不共享。只有「两个进程同时用同一个 `CARGO_TARGET_DIR` 跑同一个测试」才会撞（跨进程类，不在本次范围，见 §10）。 |

## 10. 未验证 / 剩余风险

- **Linux / Windows 未跑**：三个平台的默认临时端口范围取自各自内核文档/默认值（macOS、Windows 49152–65535，Linux 32768–60999），
  只在 macOS 实测（`sysctl`）。若管理员把 `net.inet.ip.portrange.first` 改到 31024 以下，并行 `bind(0)` 又可能拿到候选端口（bind 验证会跳过被占的，但验证到探测之间的窗口仍存在）。
- **provider check 在本机的真实触发源未定位**（§4.2）：修复消除了「依赖已释放端口」这一前提，但无法用复现证明原来那次失败不会再以别的形式出现；
  修后 app ×300（§6）里该测试 0 失败。
- 验证后的门禁里没跑 `scripts/smoke.sh` 和全 workspace `cargo test`/`gates.sh`（留给 Leader 合并前在 `main` 上跑；本分支不改生产行为）。
- **拦截型代理 / 网络扩展对 loopback connect 代答的环境**（评审 P2-3）：两个探测测试会必现失败而不是偶发（本机修后 ×450 次通过，
  说明不存在）；届时把探测做成可注入（假 probe）即可彻底不碰网络（评审 P2-8，见 issue 14）。
- `scripts/test-flake-hunt.sh` 的 `--runs 0` 会被判成 `stable (exit 0)`（评审 P2-5，见 issue 14）；单轮没有看门狗，测试二进制挂死时脚本不结束（P2-6）。
- 跨进程类：同一 `CARGO_TARGET_DIR` 下两个测试进程同时跑同一个用固定 scratch 子目录的测试（如 `export-overwrite`）会互相删文件；项目约定一个 worktree 一个 target，本次未改。

