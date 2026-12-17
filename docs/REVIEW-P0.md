# REVIEW-P0 — Phase 0 独立评审记录

> **评审时间**：2026-12-17 23:46 – 2026-12-18 00:05（CST）。**评审对象**：分支 `feat/phase0-scaffold` 的提交 `f2a19c2`。
> **方式**：Leader 起了四个彼此独立的评审代理（角色见下表）。它们都不是作者，互相不通气，各自只拿到一份
> 不含作者结论的任务书（留档在 `docs/evidence/review-brief.md`）和自己的角色段落，先读文档、源码和原始日志，再回报结论。
> 评审进行期间仓库没有改动；四份报告到齐之后才统一修复，然后按评审后的代码把两个 spike 完整重测了一遍。
> 修复本身又由另一个独立代理复核过一遍（§7）。
> 下文的 `file:line` 指评审时的提交 `f2a19c2`；修复后的位置以当前文件为准。评审引用的 `docs/evidence/spike-a-run.log` 和
> `spike-b-run.log` 的行号，对应现在的 `docs/evidence/earlier-runs/spike-a-run4-full.log` 和 `spike-b-run3-full.log`。

## 1. 结论总览

| 评审 | 角色 | 结论 | P0 | P1 | P2 | 已解决 | 未解决 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| A | 性能 / IO | ACCEPT WITH CHANGES | 0 | 2 | 7 | 8 | 1 |
| B | 架构与跨平台正确性 | ACCEPT WITH CHANGES | 0 | 2 | 5 | 7 | 0 |
| C | 安全 / 内存安全 / 许可证 | ACCEPT WITH CHANGES | 0 | 2 | 5 | 7 | 0 |
| D | 可行性与基准稳健性 | ACCEPT WITH CHANGES | 0 | 1 | 6 | 6 | 1 |
| **合计** | | **4 × ACCEPT WITH CHANGES** | **0** | **7** | **23** | **28** | **2** |

**Leader 的结论**：修复之后 Phase 0 的交付是 **ACCEPT WITH CHANGES**。7 条 P1 里 6 条已解决；剩下 2 条未解决
（D-1、A-5）卡在同一个外部条件上——整个任务期间会话一直锁屏，真实上屏的数字和 `screencapture` 截图都拿不到。
其中 D-1 是验收条件的原文要求，需要 Owner 决定怎么收口（§5）。
「已解决」的判断经过独立复核：28 条全部属实，修复没有引入新的 P0 / P1，另有 5 条 P2 也已处置（§7）。

没有 P0：四位评审都没有发现结论性错误、造假或不可接受的风险。

## 2. 发现与处置

「处置」一栏里，**代码** 指改了实现并重测或重跑了门禁，**文档** 指改了文字，**回归测试** 指为这条修复加了单元测试
（`cargo test --workspace` 现在共 20 个测试，其中 18 个在两个 spike 里）。

### 评审 A — 性能 / IO

| 编号 | 级别 | 发现（位置） | 处置 | 状态 |
| --- | --- | --- | --- | --- |
| A-1 | P1 | 「4K60 软解要 7–8 个核」是算术错误：把全管线（含离屏读回）的每帧成本当成了「光解码」，按日志自己的数字应为约 1.6–2.1 个核；「4K60 必须硬解」正建立在这个数上（`spikes/a-video-to-gpui/README.md:150-151`，`docs/ARCHITECTURE.md` §4.3、§5） | **代码 + 文档**。不再推算：新增两支 4K60 片源和「模拟播放」测法，直接实测 4K60 软解播放的帧率与 CPU（Spike A README）。架构结论改写——单轨 4K60 走软件路径可行；硬解与零拷贝的理由改为多轨余量、功耗和低端机器（D-014） | 已解决 |
| A-2 | P1 | `cpu_pct` 把两个口径不同的百分数（解码线程整个生命周期 / 进程测量窗口）相减后并排打印；`decode` 模式实际没有排除预热（`spikes/a-video-to-gpui/src/report.rs:119,157-159,318-324`，`main.rs:91`） | **代码**。进程 CPU% 一律取测量窗口内的增量；解码线程的 CPU% 另起一行并写明它的口径（带窗口的模式是整个生命周期，只解码是测量窗口），不再和进程数字并排成分解；`decode` 模式也按 `--warmup` 切窗口。重测后 `decode` 行的 `measured_s` 是 12.0 s（之前 14.0 s） | 已解决 |
| A-3 | P2 | `missed` 只数「渲染越过槽尾」，漏掉网格重置时跳过的槽和「敲钟时没有新帧」；360 次绘制只有 355 个新帧，`missed` 却是 0（`view.rs:417-421,599-608`） | **代码**。定时网格的测法整个重做（D-013）：每一拍按时间戳挑该显示的帧，解码线程被有界队列节流；报告新增 `grid` 行，分别给出 ticks、repeats、skipped、overruns、late ticks 和各自含义 | 已解决 |
| A-4 | P2 | `blocked_s` 含 1 ms 轮询的量化误差，`unblocked_fps` 因此偏高；循环重开文件的时间被算成「忙」（`decoder.rs:136,163-174`） | **文档**。轮询不变（spike 不引入条件变量）；报告里把这个数明确标成估算，写明它含每次等待最多 1 ms 的睡眠和每轮循环重开文件的开销，README 不再把它当「媒体侧上限」引用 | 已解决（披露；测法未改） |
| A-5 | P2 | 上屏数字整体缺失；README 说 `render` 列「真实上屏只会更短」不成立（真实上屏要加 `nextDrawable` 等待和 present，完全可能更长）（`README.md:166-172`） | **文档 + 重测**。那句话已删，改为「离屏数字不能外推成上屏结论」。上屏数字仍然没有：会话到交付时一直锁屏，`realtime` / `max` / `upload` 以退出码 2 结束 | **未解决**（需未锁屏会话；`docs/issues/` 第 1 条） |
| A-6 | P2 | Spike B 的「60 秒无漂移」是构造出来的：误差两侧出自同一个每次回调重新锚定的时钟，drift 在结构上必然约为 0（`spikes/b-audio-sync/src/report.rs:36-40,61-69`，`audio.rs:135-147`） | **文档**。Spike B README 的头号结论降级并写明原因；`ARCHITECTURE.md` §4.4、§5 同步改写 | 已解决 |
| A-7 | P2 | `ARCHITECTURE.md` 两处数字与日志不符：第 188 行的 −0.1 ms（证据是 −0.22）；第 245 行把不限速运行的「5–7 个核」用在 30 fps 播放的语境里 | **文档**。§4.4 那句重写；§5 改用模拟播放口径的实测值，不限速的数字单独成列 | 已解决 |
| A-8 | P2 | 每帧新分配一块 33 MB 的 BGRA 缓冲，没有池化；分配器的开销没有单独的口径（`decoder.rs:430`） | **文档**。spike 不改（它量的是没有池化时的上界）；`ARCHITECTURE.md` §4.3 把缓冲池从「备选」提为 P1 播放器的前置项 | 已解决（转为 P1 前置项） |
| A-9 | P2 | 音频时钟外推在约 4.29 s 处静默饱和（`audio.rs:141-142`；与 B-3 是同一条） | 同 B-3 | 已解决 |

### 评审 B — 架构与跨平台正确性

| 编号 | 级别 | 发现（位置） | 处置 | 状态 |
| --- | --- | --- | --- | --- |
| B-1 | P1 | Linux 的 GPUI 特性没有接：`gpui_platform` 门面在 Linux 上默认不带窗口后端和文本系统，现状是「能编译、开不了窗、没有文字」（`Cargo.toml:39`） | **代码 + 文档**。三个用 GPUI 的 crate（`editroom-app` 和两个 spike）各加一段 `[target.'cfg(target_os = "linux")'.dependencies]` 打开 `x11`、`wayland`；`AGENTS.md` §11 新增构建前提第 7 条。没有 Linux 机器，**没有在 Linux 上验证**（`ARCHITECTURE.md` §9 U3） | 已解决（平台验证待 U3） |
| B-2 | P1 | §4.2 的硬解接口草图 `send_packet(&[u8])` 丢掉 pts、dts、关键帧标志、side data，帧这边没有色彩描述、旋转、HDR 的载体，与同节自己的需求表矛盾（`docs/ARCHITECTURE.md:115-127`） | **文档**。草图重写：`PacketRef`（借用视图）、`VideoStreamInfo`、带帧级色彩描述 / 旋转 / HDR / 关键帧标志的 `DecodedFrame`，并注明 P1 以 FFmpeg 的 `AVPacket` / `AVFrame` 包装类型落地 | 已解决 |
| B-3 | P2 | 「距上次回调的时长」经 u32 往返，超过 4.29 s 被静默截断（`audio.rs:141-143`） | **代码 + 回归测试**。直接用 f64；测试 `heard_time_extrapolates_past_u32_nanoseconds` | 已解决 |
| B-4 | P2 | 非 macOS 平台 `device_latency()` 返回 `None`，设备延迟和安全偏移被当成 0，文档却把 `heard(X)` 写成通用设计（`audio.rs:293-312`） | **文档**。§4.4 写明延迟三项只有 macOS 有实现、其它平台目前按 0 计及其后果（画面早一个设备延迟），P1 要补 WASAPI 和 ALSA 的查询 | 已解决 |
| B-5 | P2 | §4.4 的同步误差均值写成 −0.1 ms，证据是 −0.21 至 −0.22 ms（`ARCHITECTURE.md:188`） | **文档**。按重测的结果重写 | 已解决 |
| B-6 | P2 | REFERENCE-MAP 的 HEVC alpha 行把 `libkvazaar` 写成了解码手段，它是编码器；FFmpeg 原生 HEVC 软解也不出 alpha 平面（`docs/REFERENCE-MAP.md:194`） | **文档**。改为：ProRes 4444 走 FFmpeg 软解；带 alpha 的 HEVC 在 macOS 走 VideoToolbox，其它平台没有软解路径，回退为不支持 | 已解决 |
| B-7 | P2 | 门禁证据的 `summary.txt` 首行是 `HEAD n/a`，无法证明它验证的是哪个提交（`scripts/gates.sh:45`） | **脚本 + 重跑**。见下文「门禁证据与提交的绑定」 | 已解决 |

### 评审 C — 安全 / 内存安全 / 许可证

| 编号 | 级别 | 发现（位置） | 处置 | 状态 |
| --- | --- | --- | --- | --- |
| C-1 | P1 | 实时音频回调里有分配内存的路径：`try_lock` 成功时往 `Vec` 里 `push`，与代码注释和 README 的「回调里不分配」矛盾（`spikes/b-audio-sync/src/audio.rs:118-129`） | **代码 + 回归测试**。抖动列表在建 `Clock` 时一次性分配 200 000 格，回调里只在未满时写入，满了就丢样本；测试 `jitter_list_never_grows` | 已解决 |
| C-2 | P1 | `Pcm::at` 可能在音频回调里 panic（除零或越界），panic 穿过 CoreAudio 线程就是整个进程崩溃（`pcm.rs:28-32`） | **代码 + 回归测试**。空片和越界索引返回静音；`decode` 拒绝空的或不成整帧的立体声输出；测试 `at_is_silent_instead_of_panicking` | 已解决 |
| C-3 | P2 | `sws_setColorspaceDetails` 的返回值没有检查，失败时色彩会静默出错（`spikes/a-video-to-gpui/src/decoder.rs:409-422`） | **代码**。检查返回值，失败时打到 stderr。流中途色域变化时不重建 scaler 的问题保留，交给 P1 | 已解决 |
| C-4 | P2 | 许可证义务表漏掉 WTFPL 的 `ffmpeg-next` / `ffmpeg-sys-next` 和其余依赖（`ARCHITECTURE.md:279-289`） | **文档**。§8 补两行，并写明发布前对全量依赖树再核一遍 | 已解决 |
| C-5 | P2 | 门禁证据无法关联到具体提交（`docs/evidence/gates/summary.txt:1`） | 同 B-7 | 已解决 |
| C-6 | P2 | 收尾路径都是 `std::process::exit`，`cpal::Stream` 永远不会被 Drop（`spikes/b-audio-sync/src/view.rs:477`，`spikes/a-video-to-gpui/src/view.rs:509`） | **代码**。Spike B 在收尾闭包里显式停掉播放，两条返回路径都先停流再退出。Spike A 没有音频流，保持原样（GPUI 的运行循环不交还控制权，见 D-012） | 已解决 |
| C-7 | P2 | `target-dir.sh` 在外盘不可用时静默返回，构建产物会落回仓库内的 `./target`（`scripts/lib/target-dir.sh:11-12`） | **脚本**。外盘目录不存在或不可写时往 stderr 打警告 | 已解决 |

### 评审 D — 可行性与基准稳健性

| 编号 | 级别 | 发现（位置） | 处置 | 状态 |
| --- | --- | --- | --- | --- |
| D-1 | P1 | 验收条件写的是「用 `screencapture` 截图」，实际入库的窗口图来自应用自己的离屏渲染（`editroom-app --capture`），README 自己也写明「它不是屏幕截图」（`docs/evidence/README.md:23-42`，`scripts/capture-window.sh:59-60`） | 披露是充分的，但验收原文没有达成。交付前最后一次核对（`ioreg -n Root`）会话仍是锁屏（`CGSSessionScreenIsLocked = true`，自 2026-12-17 19:05:28），`screencapture -l` 仍然失败 | **未解决**（需 Owner 决定，见 §5） |
| D-2 | P2 | `decode` 模式打印「预热 2.0 s」但全程计入，计量窗口是 14 s 而不是 12 s（`report.rs:92-101`） | 同 A-2 的后半 | 已解决 |
| D-3 | P2 | Spike B 的同步误差按构造测不到时钟模型的常量偏差，标题和 §5 的引用方式容易被读成绝对同步精度（`spikes/b-audio-sync/src/view.rs:319,329,364-367`） | **文档**。同 A-6 | 已解决 |
| D-4 | P2 | 评审 D 自己复跑得到 CPU 373%（记录是 407%，−8.4%），超出文档声明的「不超过 6%」；它认为原因是自己复跑时会话已解锁（`README.md:125`，`docs/evidence/earlier-runs/README.md:33`） | **文档**。容差按实际数据重写并限定条件（两个 README 的「出入」一节）。需要说明：评审 D 的「已解锁」是读错了节点（它查 `ioreg -n IOHIDSystem`，那里没有这个键），`ioreg -n Root` 显示会话始终锁屏——所以它量到的是**同一会话状态**下的出入，原先「不超过 6%」的说法本身偏窄 | 已解决 |
| D-5 | P2 | 门禁证据没有绑定 commit（`scripts/gates.sh:44`） | 同 B-7 | 已解决 |
| D-6 | P2 | 片源码率随 x264 / x265 版本漂移，换机器数字不能等值转移；ADTS 夹具的 `ffprobe` 时长是估算值，照它核对会误判夹具被截断（`gen_media.sh:35-49`） | **文档**。README 记下生成片源所用的编码器版本，写明换版本要重测；注明 ADTS 的 43.1 s 是估算、实际 65.02 s | 已解决 |
| D-7 | P2 | P1 的数字验收依赖四项 P0 没有做的前置（上屏补测、延迟校准、硬解、时间线画布），都压在「P1 第一周」；10 秒循环片源的接缝也要求换长片源（`ARCHITECTURE.md:266-272,295-297`） | **文档**。§6 的 P1 一行写明前置顺序：上屏补测 → 延迟校准 → 硬解 spike → 时间线画布 spike，之后才锁数字验收；验收用 ≥ 60 s 不循环的片源 | 已解决（前置工作本身是 P1 的待办） |

### 门禁证据与提交的绑定（B-7 / C-5 / D-5）

**原因**：入库的那一轮门禁跑在分支第一个提交之前，当时 `HEAD` 还不存在；脚本把 `git rev-parse` 的失败吞掉后打了 `n/a`。
评审 B、C、D 都指出，被提交的树本身从未被原样门禁过。

**修法**：

1. `scripts/gates.sh` 现在打印 HEAD 的短 SHA 和未提交的文件数，两者都在 `summary.txt` 首部。
2. 交付前的最后一轮门禁在一个**已提交的树上**跑，日志先写到仓库外，再拷进 `docs/evidence/gates/` 单独提交。
   所以 `summary.txt` 里的 HEAD 是被测代码的提交，「未提交文件」是 0；它和最终 `HEAD` 之间只差证据文件本身
   （一次门禁不可能包含它自己的日志）。合并之后在最终的 `HEAD` 上又把四条门禁重跑了一遍，退出码写在交付报告里。

## 3. 各评审核对过、确认无误的要点

- **A**：每个阶段的计时点与代码逐一对应；`paint_image` 确实同步做 CPU → GPU 拷贝（读了 GPUI 源码）；BGRA 字节序正确；
  BT.709 矩阵与 limited range 的处理正确；Spike B 的时钟代数自洽、回调抖动公式正确；ADTS 偏移与 1024 个采样吻合；
  两张结果表与原始日志逐行一致。
- **B**：REFERENCE-MAP 抽查 15 行，行数与职责全部与原版仓库精确吻合，目录汇总逐项一致；关于 GPUI 0.3.0 的每一条断言
  都到源码里核实；aerodesk 的教训逐条核对属实；`ffmpeg-next` 的线程数与 EAGAIN 行为属实；§4.6 的管道带宽算术正确。
- **C**：6 处 `unsafe` / FFI 逐一审计（swscale、CoreAudio 属性、`from_raw_parts`、`getrusage`、`clock_gettime`、`sysctl`），
  签名与结构体布局无误；实时路径没有阻塞锁和死锁；脚本没有命令注入面；入库内容没有凭据；供应链干净
  （没有 git 依赖、没有 `[patch]`、版本全部钉死）。
- **D**：按 README 复跑短命令，数字与记录吻合；四轮日志逐行对比，当时的容差声明成立；四支片源和两个音频夹具用
  `ffprobe` 核对；测量窗口和 CPU% 的取法与代码一致。

## 4. 各评审没能核实的事项

- 四条门禁都没有重跑（任务书禁止构建），`GATES GREEN` 只能采信日志本身。
- 真实上屏、物理音频校准、Windows / Linux：都没有条件核实。
- 评审 D 的复跑是 3 秒的短窗口，不能与 12 秒 / 60 秒的记录逐位对比。
- 评审 A 没有读 Windows / Linux 渲染后端的源码；评审 B 的 REFERENCE-MAP 抽查覆盖 15 行加全部目录汇总，
  其余约 35 行没有逐行比对；评审 C 没有审计 cpal 与 GPUI 的内部实现。

## 5. 仍未解决的两项

| 编号 | 卡在哪 | 收口需要什么 | 收口标准 |
| --- | --- | --- | --- |
| D-1 | 会话锁屏，`screencapture` 对窗口失败 | **Owner 二选一**：(a) 在未锁屏的会话里跑 `scripts/capture-window.sh docs/evidence/editroom-app-screencapture.png`；(b) 明确接受现有的离屏渲染图（`docs/evidence/editroom-app-window.png`）替代验收原文 | (a) `docs/evidence/` 里多一张 `screencapture` 产出的非空白 PNG；(b) Owner 的决定记进 `docs/decisions.md` |
| A-5 | 同上：锁屏时 GPUI 不给窗口刷新回调 | 有人在机器前解锁后跑 `spikes/a-video-to-gpui/run_all.sh` 与 `spikes/b-audio-sync/run_all.sh` | 两张表里没有 `exit 2` 行，上屏的数字写进两个 README 和 `ARCHITECTURE.md` §9 U1 |

两项都记在 `docs/issues/`（第 1、2 条）。

## 6. 评审之后作者自己补的测试，以及它查出的一个缺陷

修 B-3、C-1、C-2 时按章程「修复缺陷必须有回归测试」加了单元测试，顺带给报告里每个分位数都要经过的统计代码也加了测试。
写 `start_offset_ms`（交叉相关求解码起点偏移）的测试时，查出一个四位评审都没有抓到的缺陷：负偏移分支写成了
`n + lag as usize`，负数转 `usize` 会回绕，调试构建下相加溢出直接 panic；Release 构建靠回绕才碰巧得到正确的结果
（所以已经记录的 −21.4 ms 是对的）。已改成先取绝对值再相减，测试 `start_offset_finds_untrimmed_priming`
在两种构建下都通过。

B-3 的回归测试起初不稳定（约 5–8% 的运行失败）：测试在 `Clock::new` 之后立刻回调，偶尔和时钟的原点落在同一个时钟刻度上，
锚点是 0，而 0 在 `heard_seconds` 里是「还没有回调」的记号，于是返回 0。真实运行里音频流启动要几毫秒，碰不到这种情况；
测试改成等时钟走过原点再回调，之后连跑 300 次没有失败。

## 7. 修复之后的独立复核

「28 条已解决」是作者的自评。所以修复提交之前，又请了一个独立的复核代理（不是作者，也不是前面四位）逐条核对处置是否属实，
并专门找修复引入的新问题。它只读代码、文档和原始日志，不复述文档里的自我评价。它的结论：

- **28 条全部属实**。其中 B-1、A-4、C-3 带有已披露的保留项（Linux 没有机器验证；`unblocked_fps` 仍是估算；流中途色域变化时不重建 scaler）。
- **两条「未解决」的陈述属实**：会话仍然锁屏（`CGSSessionScreenIsLocked = true`，锁屏时刻 2026-12-17 19:05:28），
  `docs/evidence/` 里没有 `screencapture` 产出的截图。
- **修复没有引入新的 P0 / P1**。
- 它抽核了约 60 个数字（两个 spike 的 README、`ARCHITECTURE.md` §5、`evidence/earlier-runs/README.md`），与原始日志全部一致；
  还用已编译的二进制跑了几个不超过 5 秒的短命令，行为与文档相符。

它另外提了 5 条 P2：

| 编号 | 发现（位置） | 处置 | 状态 |
| --- | --- | --- | --- |
| V-1 | 模拟播放的五个计数都是关于「拍子」的，看不到「画面内容稳定落后于时间线」：解码器要是每一拍恰好供一帧、但内容晚了几帧，五个数都干净（`spikes/a-video-to-gpui/src/view.rs`，`lateness` 原先只在 `realtime` 模式采样） | **代码 + 重测**。模拟播放也采样 `lateness_ms`（每个新帧画上去时，时间线时钟比它的 pts 超前多少毫秒），报告和 JSON 里都有；README 写明名义范围是从 −半拍到 +一帧的时长。已入库的几轮里 repeats 正好等于名义值，所以之前的结论不受影响；重测后每次运行的最大滞后在 3.4–7.2 ms 之间（上限是 8.3 ms 和 25 ms） | 已解决 |
| V-2 | `repeats` 的标签写的是「nothing new due」，但它也包含 overrun 的那一拍和解码没跟上的拍（`report.rs`） | **代码 + 文档**。标签改为「the previous frame shown again」；README 的定义写明 30 fps 片源在 60 Hz 网格上名义上就有一半，多出来的才是解码没跟上 | 已解决 |
| V-3 | Spike B 的 `draw / render / interval` 三列样本包含 3 秒预热，误差统计不包含，文档没写（`spikes/b-audio-sync/src/view.rs`） | **文档**。README 的列说明写明口径。预热段同样是 60 Hz 的定时节奏，数字受影响可忽略，没有为此重测 | 已解决（披露；测法未改） |
| V-4 | Windows 上没有线程 CPU 时钟，解码线程的 CPU 会打印成 0.0，像是「解码线程没干活」（`sysinfo.rs`、`report.rs`） | **代码**。没有线程时钟的平台打印 `n/a`，JSON 里是 `null`。没有 Windows 机器，这一条路径没有运行过 | 已解决（平台验证待 U3） |
| V-5 | 非法 `--mode` 的报错漏列了 `offscreen`（`args.rs`） | **代码** | 已解决 |

复核代理没能核实的：门禁退出码本身和新增的单元测试（任务书禁止它构建）。这两项由作者在提交后的树上重跑门禁确认
（`docs/evidence/gates/summary.txt`）；Linux 的特性开关只能核到 GPUI 的源码，片源编码器的版本号只能核到 `environment.txt` 的采集记录。
