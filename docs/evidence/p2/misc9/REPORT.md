# misc9 — issue 22 与 issue 41（两项小修）· 2026-12-21

分支 `team/misc9`（基线 `main` `c3ab77e`），已吸收 `main` `96bd8bd`（caption-export9、ui-shell9 合并）。
机器 Mac16,12 · Apple M4 · 10 核 · 16 GB · macOS 27.2.1 · Rust 1.100.0 · FFmpeg 8.1。
构建/测试期间另有并行编译（load 高，未隔离负载）；`live`/`timer` 短跑时会话未锁屏，但这不是 60 s 的上屏同步测量（见「未验证」）。

## 评审 P2 处置（review of HEAD a21606b，ACCEPT WITH CHANGES，无 P0/P1）

- **P2-1**（`view.rs`）：不再用估计器末尾状态做 `live_lead_source`。`count` 在更新估计器前记下每帧的 `(lead_ms, source)`；
  测量窗口内无帧时才回退到估计器当前值。`summarize_lead_used` 按 `Summary::p50` 同一秩取中位帧的 lead 与来源。
  新增 `view::tests::{short_live_window_reports_the_source_of_the_median_lead, median_lead_source_follows_the_majority_median_frames}`。
- **P2-2**（`report.rs` / README）：`refresh_ms` 阈值由 `n > 20` 改为 `n > 0`（只要有一个帧间隔样本；`timer` 字段仍为 `null`），
  短 live 窗口仍报实测刷新率；README 明确 `refresh_ms`/`refresh_hz` 是**整个运行（含预热）** `interval_ms` 的 p50，
  `live_lead_ms` 是测量窗口内每帧所用 lead 的中位数、来源取该中位帧。新增 `report::tests::short_live_window_still_reports_the_measured_refresh`。
- **P2-3**（`docs/ARCHITECTURE.md:382/:440/:441`）：补注历史运行用的是 issue 22 之前写死的 4.167 ms lead，现缺省为实测帧间隔中位数的一半（指向 spike B README）。
- **P2-4**（`spikes/b-audio-sync/README.md`）：「上面两张带 `interval` 列的历史表」→「上面三张」。
- **P2-5**：`editroom-analysis/examples/stress.rs`、`editroom-editor/examples/integration_evidence.rs`、`editroom-magic/src/apply.rs` 测试
  在 `Editor::open` 前用 `std::path::absolute` 绝对化环境变量/CLI 传入的目录。
- **P2-6**：`docs/decisions.md` 新增 **D-019**（`Editor::open` 要求绝对路径：背景、选项、结论、理由；workspace 内部 API，
  用户可见 CLI/脚本/MCP 契约不变，评审认为无需 Owner 预先授权）。
- `docs/issues/README.md` 第 22/41 行留给 Leader 回填，本分支未动。

## 合并 main 与冲突处置

`git merge --no-ff main`（main=`96bd8bd`）在 merge commit `7c14dce` 自动合并，**无文本冲突**；合并后核对：
`resolve_open_path` / `media_files_reporting` 仍在 `docs/api/PUBLIC-API.md`，`scripts/api-snapshot.sh --check` rc 0（重新生成检查通过），
app `content.rs` 的 `resolve_open_target`/`script_open` 与 main 新改动并存，i18n key 仍 611。合并后第一次 gates 在 clippy 失败：
新测试的 `&vec![...; 25]`（`clippy::useless_vec`）与 `view.rs` 顶层 `Summary` 未用（只在测试用）；`5978a4e` 修复
（`&[...; 25]`、`Summary` 移入测试模块），随后干净树重跑 gates 10/10 全 0。

## 提交

| 提交 | 范围 |
| --- | --- |
| `a164638` | `fix(spike-b): derive the live lead from the measured refresh interval (issue 22)` |
| `4fc1ceb` | `fix(editor): resolve project open paths without the process cwd (issue 41)` |
| `95d1c46` | `fix(mcp): report unreadable import folders in warnings (issue 41)` |
| `38d1abd` | `docs(evidence): misc9 gates and spike B short run evidence (issues 22, 41)` |
| `a21606b` | `docs(evidence): refresh the workspace clippy log without null padding` |
| `9aaf604` | `fix(misc9): address review P2s for issue 22 and 41` |
| `7c14dce` | `merge: main (96bd8bd: caption-export9, ui-shell9) into team/misc9` |
| `5978a4e` | `fix(spike-b): satisfy clippy on the P2 tests and keep Summary test-only` |
| （本文件所在提交） | `docs(evidence): misc9 P2 fixes, main merge and clean-tree gates (issues 22, 41)` |

## 1. issue 22 — Spike B `live` lead 按实测刷新间隔推导

**写前检索**：基线 `spikes/b-audio-sync/src/view.rs:96`
（`git show c3ab77e:spikes/b-audio-sync/src/view.rs | sed -n '96p'`）把缺省写死为
`args.lead_ms.unwrap_or(1000.0 / 240.0)`（4.167 ms，120 Hz 帧中点），`RunState.live_lead_ms` 是初始值不是实测值。
现有帧间隔统计在 `view.rs::RunState::count` 收集（`interval_ms: Samples`），报告在 `report.rs`；
`check-spike-tables.py` 只校验 README 的历史 15 列表和对应历史日志。

**改动**：
- 新增 `spikes/b-audio-sync/src/lead.rs`：`LeadEstimator` / `lead_from_intervals`（复用 `stats::Summary::of` 求中位数）。
  `--lead-ms` 给定时恒用给定值（`flag`）；否则用 `live` 相邻帧完成时刻差（最近 31 帧）的中位数的一半（`measured`），
  少于 5 个有效间隔时用 4.167 ms 兜底（`default`）；非有限/非正间隔忽略；中位数抗迟到帧与抖动。
  60 Hz → 8.33 ms，30 Hz → 16.67 ms。
- `view.rs`：每帧用 `state.lead.lead()`；`count` 在更新估计器之前记下该帧实际使用的 `(lead_ms, source)` 并按测量窗口收集；
  `Outcome.live_lead_ms` = 测量窗口内所用 lead 的中位数，`Outcome.live_lead_source` = 该中位帧的来源（`summarize_lead_used`）；
  readout 追加 `lead … (source)`。
- `report.rs`：新增 `live:` 行（lead / source / 实测 refresh ms 与 Hz）；`RESULT_JSON` 的 `live_lead_ms` 改为实际值，
  新增 `live_lead_source`（`flag`/`measured`/`default`/`null`）、`refresh_ms`、`refresh_hz`（仅 `live` 有值，`timer` 为 `null`；
  `interval_ms` 有任一间隔样本即报，是整个运行含预热的 p50）；
  `RESULT_ROW` 末尾追加第 16 列 `lead`（`timer` 为 `-`）；`RESULT_ROW` 既有 `interval` 列在 `live` 下即实测帧间隔 p50。
  `run_all.sh` 表头/说明/失败行同步到 16 列；`--lead-ms` 负值/非有限值拒绝（`args.rs`）。
- `README.md`：更新 lead 机制说明与列说明，新增「live lead 的推导（issue 22，2026-12-21）」一节；
  **历史数字（2026-12-18 锁屏、12-19 解锁、12-20 内置扬声器表）原样保留**，只加注当时缺省为固定 4.167 ms。
- `check-spike-tables.py` 未改：它核对的历史日志与 README 表都是 15 列且文件未动，`--check` 仍 rc 0（见 `check-spike-tables.txt`）。

**红→绿**：
- 红（基线代码）`:96 args.lead_ms.unwrap_or(1000.0 / 240.0) / 1000.0` — 30 Hz 时 lead 仍 4.167 ms。
- 绿：`cargo test -p editroom-spike-b-audio` 24/24 通过（`spike-b-unit-tests.log`，P2 后重跑），新增 11 个测试：
  `lead::tests::{lead_is_half_the_median_frame_interval, jitter_and_late_frames_do_not_move_the_median,
  too_few_samples_keep_the_fallback_until_measured, explicit_lead_ms_overrides_the_measurement,
  measurement_follows_a_refresh_rate_change, invalid_intervals_are_ignored}`、
  `report::tests::{json_records_the_measured_refresh_and_lead, result_row_appends_the_lead_column,
  short_live_window_still_reports_the_measured_refresh}` 与
  `view::tests::{short_live_window_reports_the_source_of_the_median_lead, median_lead_source_follows_the_majority_median_frames}`。
- 离屏/短跑逻辑验证（P2 之前于 14:26 跑，行为在短窗口之外的字段不变；不当作上屏同步结论）：
  - `spike-b-timer-short.log`：`--mode timer --seconds 3 --warmup 1 --gain 0 --json` rc=0；
    `RESULT_ROW …|16.68|-|-`（16 列，后两列 `offset`/`lead` 为 `-`）；`RESULT_JSON` 中 `live_lead_ms/live_lead_source/refresh_ms/refresh_hz` 全 `null`。
  - `spike-b-live-short.log`：`--mode live --seconds 3 --warmup 1 --gain 0 --json` rc=0，101 帧；
    运行中实测 `interval_ms.p50 = 33.138 ms` → `refresh_hz = 30.18`，`live_lead_ms = 16.661`、`live_lead_source = "measured"`，
    报告行 `live: lead 16.661 ms (measured) · measured refresh 33.14 ms (30.2 Hz)`；`RESULT_ROW` 第 16 列 `16.66`。
    本轮在窗口开始约 1 s 后刷新从 60 Hz 降到 30 Hz（interval 均值 25.81、p50 33.14），估计器跟着切换，
    所以 3 s 短跑的 drift/mean 衡量的是切换过程（drift +8.25），**不是**同步精度结论。
  - `spike-b-live-short-settled.log`：加长预热（`--warmup 3 --seconds 3`）的一次尝试遇到 display link 停发帧，
    5 s 后 watchdog 以 exit 2 结束（`WATCHDOG` 行），未产生有效行；按原样保留，不当作结果。

## 2. issue 41 项 — `Editor::open` 不再按进程 cwd 解析相对路径

**写前检索**：`crates/editroom-editor/src/project_io.rs::Editor::open`（基线第 50 行）用 `std::path::absolute(path)`
（即进程 cwd 相对）；库里没有 `prepare_open`。`resolve_save_path`（同文件）与 #30 评审结论（`docs/REVIEW-P4.md`）
已经定义了 Save As 的规则（工程文件目录 → `$HOME`，绝不 cwd，拒绝盘符相对路径）。调用方检索：app
`cli.rs::build_editor`（`--open`）、`content.rs::{open_path_core, script_open}`、拖入（绝对路径）、
MCP `engine.rs::Engine::new`/`tool_open_project`（已先 `absolute()`）、`editroom-magic/src/cli.rs`（两处直接传参）、
测试/示例；无「最近文件」调用方。app 的 Open 是自绘路径对话框（无原生文件选择器）。

**改动**：
- `project_io.rs`：抽出共享核心 `resolve_project_path(current_project, home, path, verb)`，`resolve_save_path` 委托它（错误文案不变）；
  新增公开 `resolve_open_path(current_project, path)`（绝对路径照用；相对路径按当前工程文件目录，无工程文件按用户主目录；
  拒绝 Windows 盘符相对路径与无 base；绝不 cwd）；`Editor::open` 要求绝对路径（`absolute_open_path`），相对路径直接返回
  `Unsupported` 错误并说明交给调用方解析；`lib.rs` re-export；`docs/api/PUBLIC-API.md` 增加一行。
- app：`content.rs` 新增 `resolve_open_target`；`open_path_core` 用它解析（绝对路径/拖入/已解析的 CLI/脚本路径原样，相对路径按当前工程目录或主目录）；
  `perform_pending_core` 的 `PendingAction::OpenProject` 在新建 tab **之前**解析（避免换成空 tab 后丢掉基准目录）；
  `script_open` 用既有 `cli::resolve_from_cwd`（脚本 `open` 保持 cwd 语义）并在 stderr 打印 `editroom-app: opening <abs>`；
  `cli::build_editor` 的 `--open` 同样显式 cwd 解析并 stderr 打印解析路径（`--save` 的既有 cwd 语义与行为不变）。
- `editroom-magic --open`：以 `std::path::absolute` 显式按 CLI cwd 解析后再 `Project::load`/`Editor::open`；`run_export` 临时/保存的 room 路径同样绝对化。
- i18n：`Key::DialogOpenHint` 四语（en/zh-Hans/zh-Hant/ja）更新为与 Save As 同一规则说明（未增删 key，Key 仍 611；`docs/I18N.md` 不用改）。
- `docs/E2E.md`：Save As / Open 对话框与 CLI/脚本 `--open`/`open` 规则同步说明；§2.2 `open <path>` 行注明 cwd 相对并 stderr 打印解析路径。

**红→绿 / 测试**（`docs/evidence/p2/misc9/test-workspace.log` 中均 ok）：
- `project_io::tests::open_refuses_relative_paths_instead_of_using_the_cwd`（`Editor::open("relative.room")` 被拒；绝对路径照用）
- `project_io::tests::resolve_open_path_uses_project_folder_home_and_refuses_relative_without_base`（含根目录工程、空/缺失 home、绝对路径）
- `editroom-editor/tests/project_files.rs::relative_save_resolves_beside_the_project_file_and_open_from_the_current_folder`
  （原断言「相对 open 按 cwd」改为：`Editor::open` 拒绝 cwd 相对路径，`resolve_open_path(Some(&beside), "cut-next.room")` 解析到工程旁并可打开）
- `editroom-app content::tests::open_path_resolves_relative_paths_beside_the_project_or_cwd_for_scripts`
  （`PendingAction::OpenProject("next.room")` 按当前工程目录解析；绝对路径原样；`script_open` 相对路径按 cwd 并调用绝对路径）
- `editroom-app cli::tests::cli_open_relative_paths_resolve_from_the_process_cwd`
  （真实相对 `--open` 从 cwd 解析到临时 room，`project_path` 为绝对路径且 canonical 一致）
- 基线对照：`git show c3ab77e:crates/editroom-editor/src/project_io.rs | sed -n '50,51p'` 为 `let path = std::path::absolute(path)?;`（旧行为）。

## 3. issue 41 项 — MCP `import_media` 不可读子文件夹回报

**写前检索**：`crates/editroom-mcp/src/engine.rs::collect_media_files` 用 `editroom_project::Folder::media_files`
（`crates/editroom-project/src/folders.rs`），后者对不可读子目录只 `eprintln!` 后跳过；工具结果只有 `imported`/`failed`，看不到跳过。
app 的文件夹导入也用 `Folder::media_files`（须保持 stderr 日志行为）。

**改动**：
- `editroom-project/src/folders.rs`：新增 `Folder::media_files_reporting(path) -> (Vec<String>, Vec<String>)`，
  返回同一份文件列表 + 不可读文件夹/条目消息（`cannot read folder …`/`cannot read a folder entry …`/`cannot inspect …`）；
  `media_files` 调它并把消息按原样 `eprintln!("editroom-project: …")`。扫描实现只一份（`collect_media_files` 增加 `unreadable` 输出参数）。
- `editroom-mcp/src/engine.rs`：`collect_media_files` 改用 `media_files_reporting`，把 warnings 既写 stderr（`editroom-mcp: …`）又收集进
  `tool_import_media` 的新增结果字段 `"warnings": [...]`（总是存在，干净时为 `[]`；`imported`/`failed` 语义不变；缺失路径/不可读根仍是工具错误）。
- `tools.rs`：`import_media` 工具描述同步说明 `warnings`（不可读文件夹的其余可读文件仍导入）。

**测试**（`test-workspace.log` 中均 ok）：
- `editroom-project folders::tests::media_files_reporting_returns_unreadable_subfolders`（chmod 000 子目录；至少 5 个；root 下自动跳过；
  `media_files_reporting` 报 1 条 `cannot read folder` 且含路径，`media_files` 在锁定状态下返回同样文件）
- `editroom-mcp engine::tests::import_media_folder_reports_unreadable_subfolders_in_warnings`（可读 `a.wav` 导入、`failed=[]`、
  `warnings=[[cannot read folder … Locked …]]`；解锁后再导入可读目录 `warnings=[]`）

## 门禁（合并后干净树；HEAD `5978a4e`，uncommitted files: 0）

`CARGO_JOBS=3 LOG_DIR=docs/evidence/p2/misc9 scripts/gates.sh` → `GATES GREEN`，summary 10/10 exit 0（`summary.txt`）：
build=0、test=0（`test-workspace.log`，74 个 `test result: ok`，0 failed）、clippy=0（`clippy-workspace.log`，本次实际 Checking
editroom-{mcp,magic,app,analysis,editor} 与 spike-b 后 Finished，非 75 字节缓存命中）、fmt=0（`fmt.txt`）、build-evidence=0、
clippy-evidence=0、api-snapshot=0、dup-ledger=0、dup-selftest=0、smoke=0（临时 `.media` 符号链接已删）。`build.log` 为 build 门禁输出。
另：`python3 docs/evidence/p2/wave4-tools/check-spike-tables.py --check` rc 0（`check-spike-tables.txt`，README P2 编辑后重跑）；
`cargo test -p editroom-spike-b-audio -j 3` 24/24（`spike-b-unit-tests.log`）。`docs/api/PUBLIC-API.md` 两处新增
（`resolve_open_path`、`media_files_reporting`）已入库并通过 api-snapshot。

门禁前第一次合并后跑 gates 曾因上述 clippy 两处失败（`build.log` 前的临时日志未入库），修复 `5978a4e` 后由上面的干净树门禁覆盖。

## 未验证 / 注意

- **没有重测 60 s 的 60/30 Hz 上屏同步**：只做了 3 s 离屏 `timer` 与 3+1 s 的 `live` 短跑验证逻辑（会话未锁屏，但机器负载高，
  且不是 60 s 窗口）；30 Hz 刷新状态的原因仍未查。`live` 短跑里 60→30 Hz 的切换使 mean/drift 不代表同步精度；
  第二次加长预热尝试遇到 display link 停发（watchdog exit 2），见上。
- `spike-b-live-short-settled.log` 是失败尝试，保留备查；上屏同步的数字验收仍需在解锁会话按 README 跑 60 s 后回填。
- Windows 专属测试（`drive_relative_open_paths_are_refused` 等）与 Windows 的 chmod/权限行为未在 Windows 上实跑；
  MCP/folders 不可读目录测试是 `#[cfg(unix)]`，root 下自动 SKIPPED。Linux/Windows 未实机。
- app 的 Open 对话框只做了逻辑/探针测试与 i18n 文案更新，未拍真窗口截图；`smoke.sh` 覆盖窗口渲染未变。
- `check-spike-tables.py` 仍按历史 15 列日志核对历史表；新 16 列 `RESULT_ROW` 由 `report::tests` 覆盖，本次没有往 README 塞新表。
- `docs/issues/README.md` 的 issue 22/41 行未改（留给 Leader 回填）；`docs/FULL-PARITY.md` 的 issue 41 残余行也未改。
- 合并 `main` `96bd8bd` 后没有在 Windows 上实跑；Linux/Windows 仍只做静态核对。
