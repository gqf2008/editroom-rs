# 内置扬声器上的音画同步测量（2026-12-20，issue 10 剩余项之一）

## 授权与范围

Owner 在 Leader 提出「要不要临时把系统默认输出切到内置扬声器测一次音画同步（测完切回）」后回复「要」。
本测量只做这一件事：临时切换系统默认输出设备 → 跑一次 Spike B `live`（60 s）→ 还原。不改其它系统设置。

## 测量前状态

- `kAudioHardwarePropertyDefaultOutputDevice`（cpal `default_output_device()` 用的） = **105 ToDesk Virtual Audio**；
  `kAudioHardwarePropertyDefaultSystemOutputDevice` = 113 MacBook Air扬声器；`vdev-audio A/B`（8 ch 虚拟设备）未选。
- 系统音量：`output volume:81, output muted:true`；会话未锁屏（`CGSSessionScreenIsLocked` 无）；load 2.04 → 1.48；
  电源为 AC、`lowpowermode 0`（测量结束后随即查看，输出见 `power-state-after.txt`；未写入 `session.log`）。
- 二进制：`/Volumes/DataExt/tmp/cargo-targets/onscreen4-6f2376fc/release/spike-b-audio`
  （sha256 `b39a3537da275639fc83b33db02701a549381a79d4ed0e78ecfd6eaf34c79cf8`；spike 源码自 Wave 3 起未改：
  `git diff 96f7dfd..HEAD -- spikes/b-audio-sync/src spikes/b-audio-sync/gen_media.sh spikes/b-audio-sync/run_all.sh` 为空）。

## 操作（原始记录 `session.log`）

1. `caffeinate -d -i -u -t 600` 后台起（结束 kill；kill 未写入 `session.log`，评审时 `pgrep` 确认无该进程残留）。
2. 用 `audio_default.swift set "MacBook Air扬声器"` 把 DefaultOutput 与 DefaultSystemOutput 一并设为设备 113；
   复读：`defaultOutput=113 MacBook Air扬声器 [default-output]`。
3. 记录内置扬声器原音量/静音（81 / muted true），临时 `set volume output muted false`、`volume 30`
   （Spike B 的 beep 幅度本来就只有 0.02，30% 音量足够听见又不吵）。
4. 运行 `spike-b-audio --json --label beeps-wav-builtin-live --mode live --input spikes/b-audio-sync/.media/beeps-48000.wav --seconds 60` → **exit 0**。
5. 还原：内置扬声器音量/静音回到 81/true → DefaultOutput 切回 `ToDesk Virtual Audio`（105）→ 音量/静音回到 81/true；
   复读与测量前逐项一致（见 `session.log` 末尾）。会话前后均未锁屏。

## 结果

`spike-b-live-builtin.log` 的 `RESULT_JSON`（原始行）：

```text
input               mode  frames   mean    p50    p95    p99    max   drift  latency    cb  interval-p50  lead  callbacks
beeps-wav (builtin) live    1800  +3.88   3.91   4.06   4.09   4.11   +0.02    7.58   256        33.32  4.17      11847
beeps-wav (ToDesk)  live    3600  +4.02   4.02   4.14   4.14   9.39   -0.12    5.33   256        16.67  4.17      11833   （2026-12-19 轮）
```

（`mean/p50/p95/p99/max/drift/latency/interval` 单位 ms；`p50/p95/p99/max` 为 |误差| 分位；`device`：「MacBook Air扬声器」，48000 Hz，256 帧回调，
latency_frames 364 = **buffer 256 + device 60 + safety 48** → **7.583 ms**；ToDesk 轮 buffer 256 + device 0 + safety 0 → 5.333 ms。）

读数：

- **设备时钟 live 同步在内置扬声器上实测**：mean +3.88 ms、|e| p50 3.91 / p95 4.06 / p99 4.09 / max 4.11 ms、60 s drift **+0.016 ms**；
  音频回调 11847 次、jitter p95 0.02 ms / max 0.119 ms。
- **lead 是固定的 4.167 ms**（`--lead-ms` 缺省 1000/240，按 120 Hz 一帧中点写死），所以 mean ≈ +4.17 − 0.29。
  本轮 GPUI 刷新回调只给了 **30 Hz**（1800 帧/60 s、`interval` p50 **33.32 ms**）而不是 12-19 夜的 60 Hz；
  30 Hz 下一帧中点是 16.7 ms，因此本轮**不是帧中点对齐**。刷新率为何从 60 Hz 降到 30 Hz 未查（测量后查看为 AC、`lowpowermode 0`，见 `power-state-after.txt`）；记为 issue 22
  （`--lead-ms` 缺省应按实测刷新率推导，且应记录运行时的刷新率）。
- 与 12-19 ToDesk 轮对比要小心口径：设备不同（延迟 7.58 vs 5.33 ms）、刷新率不同（30 vs 60 Hz）、各自单次运行。
  可说的是：两轮 `|e|` 的 p50/p95/p99 都贴着各自的 lead（+3.9 ~ +4.1 ms），60 s 内 drift 都在 0.2 ms 以内。
- CoreAudio 属性读数：device 60 帧（1.25 ms）+ safety 48 帧（1.00 ms）= 108 帧 ≈ 2.25 ms，加 256 帧缓冲 = 364 帧 = 7.583 ms。
  只是属性读数，不是物理校准。

## 未验证 / 注意

- **没有耳听验证**：测量脚本能证明音频流在内置扬声器上打开并按设备时钟走，不能证明人耳听到了什么；「听到」仍为计算值。
- **绝对对齐（issue 3）仍待办**：需要物理回路（虚拟回环设备或手机慢动作录像）校准常量偏差；本测量不回答它。
- 显示管线固有延迟（`nextDrawable`/present/一帧停留）未测。
- 单次运行；30 Hz 刷新状态的原因未查。
- 评审（独立评审者）人工逐格核对本报告与 README 新表对得上原始日志；`docs/evidence/p2/wave4-tools/check-spike-tables.py` 尚未纳入本节，记 issue 23。
- 评审指出的延迟分解错误（初稿写成 device 108 + safety 0）已按原始日志改为 device 60 + safety 48（总和 364 帧不变）。
- `run_measurement.sh` 里的路径（helper、二进制、WAV）是本次机器/外盘路径，按需改；`audio_default.swift` 只用 CoreAudio 默认设备属性，不改其它设置。
