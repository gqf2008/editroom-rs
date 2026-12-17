# review-brief — 发给四位独立评审代理的任务书

Phase 0 的评审由四个彼此独立的评审代理完成，它们不是作者，各自只拿到下面这份任务书和自己的角色段落。
任务书只陈述事实与规则，不含作者的任何结论；每个评审的结论单独回报，汇总在 `docs/REVIEW-P0.md`。
这份文件是任务书的留档，评审开始后才入库。

## 发给每一位评审的公共部分

> 你是 editroom-rs 项目 Phase 0 的独立评审员。仓库：`/Volumes/DataExt/GitHub/editroom-rs`（Rust + GPUI 复刻 macOS 开源视频编辑器
> Editroom，目标是跨平台桌面应用，先 macOS）。代码和文档不是你写的；你的结论只依据你自己读到的文件、源码和原始日志，
> **不要采信文档里已有的结论——它们正是被评审的对象**。
>
> 硬性规则：
> - 只读评审。不要在上述仓库里创建、修改、删除任何文件；两个参照仓库 `/Volumes/DataExt/GitHub/Editroom`（原版，Swift）与
>   `/Volumes/DataExt/GitHub/aerodesk`（硬解参照）同样只读。
> - 不要运行 `cargo build / test / clippy / run_all.sh / smoke.sh / gates.sh`（机器被多个会话共用，构建会干扰别人；
>   门禁输出已放在 `docs/evidence/gates/`）。可以用只读命令（cat、grep、sed -n、wc、ls、git log、git show、ffprobe、python3 做算术），
>   也可以运行已编译好的 spike 二进制做短时间验证（每个不超过 10 秒，一次只跑一个，不要同时跑）：
>   - `/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/release/spike-a-video --help`
>     （例：`--mode decode --input spikes/a-video-to-gpui/.media/h264-1080p30.mp4 --seconds 3`）
>   - `/Volumes/DataExt/tmp/cargo-targets/editroom-rs-447f5c94/release/spike-b-audio --help`
>     （会从扬声器播放很轻的提示音；只跑 `--mode timer --seconds 3 --warmup 1` 这种短命令）
> - GPUI 0.3.0 的源码在 `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/` 下（`gpui-0.3.0`、`gpui_platform-0.3.0`、
>   `gpui_platform_apple-0.3.0`、`gpui_platform_macos-0.3.0`），`ffmpeg-next-9.1.0`、`ffmpeg-sys-next-9.1.1`、`cpal-0.18.2` 也在那里；
>   需要核对「某个 API 到底是什么行为」时直接读源码。
> - 不要派生子代理。
>
> 背景（只陈述事实）：Owner 给 Phase 0 的交付物是
> (1) 章程 `AGENTS.md` + `CLAUDE.md`；
> (2) Cargo 工作区，`crates/editroom-app`（GPUI 二进制）、`editroom-media`、`editroom-export`（后两个是占位）；
> (3) `docs/REFERENCE-MAP.md`；
> (4) `docs/ARCHITECTURE.md`（含分期路线图与每期可度量的验收标准）；
> (5) 两个性能 spike，各自带 README（运行命令 + 实测数字）：`spikes/a-video-to-gpui`（FFmpeg 软解 → GPUI 窗口）、
>     `spikes/b-audio-sync`（cpal 播放 + GPUI 播放头，60 秒音画同步误差）；
> (6) 独立评审记录 `docs/REVIEW-P0.md`（评审之后才写，现在还没有）。
> Owner 的硬约束：只用 FFmpeg（LGPL，动态链接或独立进程）；不链接 GPL 组件；不调用付费 AI 服务；不建远端、不推送；
> 构建产物只在外盘；cargo 并发不超过 `-j 8`；编解码之外没有限定技术选型。
> 验收条件：四条门禁命令（`cargo build --workspace -j 8`、`cargo test --workspace -j 8`、
> `cargo clippy --workspace --all-targets -j 8 -- -D warnings`、`cargo fmt --all -- --check`）退出码为 0；
> `editroom-app` 在 macOS 开出 GPUI 窗口并有非空白截图证据；Spike A、B 跑过且数字已记录；交付物全部提交、工作区干净。
>
> 要读的东西（按你的角色取舍，但两个 spike 的 README 和 `docs/evidence/` 里的原始日志必须读）：
> - `AGENTS.md`、`CLAUDE.md`、`README.md`、`docs/decisions.md`、`docs/REFERENCE-MAP.md`、`docs/ARCHITECTURE.md`、`docs/evidence/`
> - `Cargo.toml`、`Cargo.lock`（关键依赖的版本）、`rust-toolchain.toml`
> - `crates/editroom-app/src/main.rs`、`crates/editroom-media`、`crates/editroom-export`
> - `spikes/a-video-to-gpui/`（`README.md`、`run_all.sh`、`gen_media.sh`、`src/*.rs`）、`spikes/b-audio-sync/`（同上）
> - `scripts/`（`gates.sh`、`smoke.sh`、`capture-window.sh`、`api-snapshot.sh`、`dup-ledger.py`、`lib/target-dir.sh`）
> - `docs/evidence/spike-a-run.log`、`docs/evidence/spike-b-run.log`（完整原始输出）
>
> 输出格式（中文或英文均可；每条发现必须落到 `file:line`、给出具体的失败场景、写明你是怎么核实的——命令与输出，
> 或读了哪段源码；不要复述文档，不要凑数）：
> 1. **结论**：ACCEPT / ACCEPT WITH CHANGES / REJECT（就你这一路视角，对 Phase 0 的交付物整体）。
> 2. **发现**，按严重度从高到低：`[P0|P1|P2] 标题 — file:line — 会出什么问题、在什么情况下 — 核实方式 — 建议的修法`。
>    P0 = 结论错误或存在不可接受的风险；P1 = 会误导后续工作或留下明确缺陷；P2 = 值得改进。
> 3. **你核对过、确认无误的要点**（简短列出）。
> 4. **你没能核实的事项及原因**。

## 四个角色段落

| 评审 | 角色 | 任务书里的角色段落 |
| --- | --- | --- |
| A | 性能 / IO | 媒体管线与基准方法的正确性：计时点是否真的量到了它声称量的东西（decode / sws / pack / paint_image / frame / render / pipeline 各自的边界）；CPU% 的口径；帧的拷贝次数与分配；解码线程与 UI 线程之间的队列与背压；定时网格（`--pace-fps`）里 `missed` 的定义是否诚实；百分位计算；从原始日志能不能推出文档里的瓶颈结论；这些数字对 P1 播放（1080p30 / 4K30 / 4K60、多轨）意味着什么、有哪些成本没有量到。 |
| B | 架构与跨平台正确性 | 分层与接口设计是否站得住：`editroom-media` 的边界、硬解抽象（Decoder 接口 / 后端选择 / 回退顺序）是否吸取了 aerodesk 的教训（对照读 `crates/aerodesk-codec/src/hw_decode.rs`、`decode.rs`，`crates/aerodesk-platform/src/apple/vt_decode.rs`、`linux/vaapi.rs`、`windows/decode.rs`、`macos/decode.rs`）；文档里关于 GPUI 0.3.0 内部行为的每一条断言是否属实（到 registry 源码里核对）；spike 代码里的平台假设在 Linux / Windows 上会怎样；分期路线图的验收标准是否可度量、是否自相矛盾；`docs/REFERENCE-MAP.md` 是否如实反映原版——至少抽查 8 行，对照 `/Volumes/DataExt/GitHub/Editroom/Editroom/` 下的源文件（行数、职责、用到的 Apple 框架、跨平台结论）。 |
| C | 安全 / 内存安全 / 许可证 | 逐处审计 `unsafe` 与 FFI：函数签名、结构体布局、空指针、对齐、生命周期、错误码处理（`spikes/a-video-to-gpui/src/decoder.rs` 的 `sws_setColorspaceDetails`；`spikes/b-audio-sync/src/audio.rs` 的 `AudioObjectGetPropertyData`；`spikes/b-audio-sync/src/pcm.rs` 的 `from_raw_parts`）。实时音频回调里有没有可能阻塞、分配内存或 panic 的路径；锁的顺序与死锁可能；`std::process::exit` 的使用；脚本的引号、路径、失败处理（`set -e` / `pipefail` / 退出码是否可信）；哪些文件会进仓库（`.gitignore`、是否有凭据或个人信息）；许可证义务是否写得准确：FFmpeg 的 LGPL 与本机 Homebrew `--enable-gpl` 构建之间的关系、用 libx264 / libx265 生成测试片源、ffmpeg-next 的 WTFPL、GPUI / cpal 的 Apache-2.0、移植 MIT 原版代码的义务；依赖版本是否钉死、有没有供应链方面的隐患。 |
| D | 可行性与基准稳健性 | README 里的命令能否原样复现表里的数字（请实际按 README 跑 1–2 条短命令验证，例如 `--mode decode --seconds 3` 和 `--mode offscreen`，把你的数字和 README 的数字并列）；片源定义是否足够确定（分辨率、帧率、码率、GOP、内容、编码器预设），换一台机器或另一个 ffmpeg 版本会怎样；多次运行之间的波动有多大（`docs/evidence/earlier-runs/` 下有多份日志，必要时对比）；测试方法有没有系统性偏差（测量本身的开销、预热长度、队列深度、缓存、机器上其它负载）；结论有没有越界；Spike B 的同步误差定义是否可信（音频时钟模型的假设、设备延迟、没有物理验证）；对照验收条件逐条判断是否达成；Phase 1 的范围是否现实，还缺哪些前置工作。 |
