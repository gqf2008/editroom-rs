# REVIEW-P2 — 完整复刻阶段（Wave 1 + Wave 2）独立评审记录

> 评审对象：main 上各工作流分支（均基于 `d55b3ff` 或其后 `263d3ac`），由 Leader 起独立评审代理（非作者、只读源码/diff/证据），
> 结论 ACCEPT / ACCEPT WITH CHANGES / REJECT。P0/P1 一律在工作区修复并补回归测试、重跑门禁与证据后合并；
> Leader 在合并时做必要的跨分支集成适配并复跑 `scripts/gates.sh`。评审细节在各分支报告 `docs/evidence/p2/<stream>/REPORT.md`。

## 1. 结论总览

| 评审 | 对象 | 结论 | P0 | P1 | 处置 |
| --- | --- | --- | ---: | ---: | --- |
| W1 | magic-parity | ACCEPT WITH CHANGES | 1 | 5 | 修复后合并 `263d3ac` |
| W2 | mcp-parity | ACCEPT WITH CHANGES | 0 | 1 | 修复后合并 `0a9ebc9` |
| W3 | video-render | ACCEPT WITH CHANGES | 0 | 3 | 修复后合并 `e9b0b2b` |
| W4 | analysis-parity | ACCEPT WITH CHANGES | 0 | 4 | 修复后合并 `d817bb4` |
| W5 | audio-parity | ACCEPT WITH CHANGES | 0 | 3 | 修复后合并 `c16651d` |
| W6 | core-parity | ACCEPT WITH CHANGES | 0 | 3 | 修复后合并 `7aaa592` |
| W7 | ui-parity | ACCEPT WITH CHANGES | 0 | 1 | 修复后合并 `e3a1013` |
| W8 | integration-parity | ACCEPT WITH CHANGES | 0 | 3 | 修复后合并 `def7308` |

## 2. 发现与处置

### W1 magic-parity（P0×1, P1×5）
- P0 UTF-8 切片 panic（`mentions.rs:840-841` 中文前缀按字节回退）→ 字符安全回退；回归测试「把视频从 5 秒到 8 秒剪掉」。
- P1 远端请求泄漏绝对路径 → 只送 folder name；P1 密钥：本地端点不注入 env key、非 loopback 明文 http+key 拒绝、错误体脱敏、`requires_key` 修正；P1 `apple-local` cfg 门禁/可用性；P1 远端 HTTPS 不可用 → pinned `ureq =2.12.1` + rustls（BYO key，默认关、`EDITROOM_MAGIC_REMOTE=1`）；P1 `--apply` 无 `--save/--export` 丢结果 → usage 错误。
- P2：dry-run 不写历史、`apply_edit` 先校验、Blade 报错、HTTP 总 deadline + URL 校验、排除 169.254、REPORT 差距清单、门禁日志入库。

### W2 mcp-parity（P1×1）
- P1 `save` 可覆盖任意文件（含源素材）→ `.room/.cutplay` 扩展名校验 + dev+ino/canonical/大小写比较 + 拒绝素材/工程/导出目标。
- P2：`add_clip` 失败回滚、worker shutdown 取消导出+有界 join、HTTP 总 deadline/重复 Origin/Content-Length 严格化、export 超时竞态、`--save` 在 `open_project` 后清空、stdio 超长行、数字轨道排序、文档。
- 合并适配（core 合入后）：Clip 字面量默认字段；move_clip/move_clips 已实现而更新测试；`set_in_point/out_point` Result 透传为工具错误。

### W3 video-render（P1×3）
- P1 Solid 层忽略 Transform（证据描述不实）→ 与 media 同 fit→transform→逆映射，且 Solid 不调色；重出证据（旋转 Screen PiP 可见，compare 2.0057/255）。
- P1 描边半宽 → 外扩 `outline_px`，粗体面不再二次加粗。
- P1 无画布/帧尺寸上限/OOM/溢出 → 64MP/16384 上限、checked_mul、受检 reframe 算术、时间校验。
- P2：重叠 fade 用 min+clamp、title 忽略 blend/transform/grade、probe/alpha 缓存、倒放回退 note、`.cube` 64MiB 上限、导出覆盖/保护路径/空时间线/子进程 reap、测试不再静默跳过、REPORT 修正。
- 合并适配：render adapter 读 core typed Clip 字段（grade/transform/blend/text/transitionIn/freeze/ramp/fade curves/color）并保留 other 兜底 + typed 回归测试；Clip 字面量补 `..Clip::default()`；clippy 清理补提交 `cb35505`。

### W4 analysis-parity（P1×4）
- P1 HTTP tagger 未限 loopback → loopback-only 解析 + 拒绝 CRLF/远端；P1 chunked 非 ASCII 切片 panic + 无上限 → 字节解码 + 4MiB 上限；P1 超时 kill 只杀直接子进程 → process_group + killpg + reader 不 join；P1 显式路径 flavor 恒为 whisper.cpp → 按 help/文件名判定。
- P2：解析优先级文档对齐、占位符单趟替换、子进程输出上限、contact sheet 夹取/单遍解码/768、坏输出测试、跳过可见、脚本打 HEAD、私有工作目录、复用结论。

### W5 audio-parity（P1×3）
- P1 下行扩展器 no-op → 真实衰减 + 测试；P1 `limit_aligned` 短于延迟（248 帧）静音/错位 → 修正 + 1/100/247/248 帧测试；P1 ducking 不查参考轨可听性 → audible 先算 + 测试。
- P2：audible-only 计划、sample_rate 校验、响度不可测时跳过归一化、视频 fade 锚 clip.start/end、全局帧取整防 A/V 漂移、软件回退仅 libopenh264（禁 x264/x265）、true_peak 校验、纯音频时间线、WAV 4GiB 守卫、Windows rename 说明、内存仅可听轨、取消/失败清理、meter 正值、scrub 边界、去伪断言、EqualPower 不入 JSON、REPORT/证据修正。

### W6 core-parity（P1×3）
- P1 波形测量用绝对源时间索引区间相对波形 → 相对索引 + source_start>0 测试；P1 WAV true-peak 上限 −1.5 应为 −1.1 → `Option<f64>` 按格式；P1 captions 三目语义（空选择/删除路径）→ 对齐原版 + 测试。
- P2：Render IR grade 仅 video/image 且非 neutral/off、TextDraw 按 canvas 高度缩放、DuckSpec 仅可听音轨、AudioClipPlan 补区间/crossfade、setter 有限性校验、EqualizerPreset 顺序、CaptionBlock 取整/裁剪、set_hdr/set_fade、HashSet 重叠、报告/门禁 HEAD。

### W7 ui-parity（P1×1）
- P1 Sticky trim 死路径（`drag.finish()` 对 Sticky 恒 None）→ 用拖拽 preview delta 直接调 `Editor::sticky_trim` + 单测 + E2E 断言（相邻 clip 4.8、⌘Z 恢复）；REPORT 不实句修正。
- P2：`pill_prominent` 去 Box::leak；true peak 在 As mixed 下 `force_limit`；range 走重编码 + 测试；custom Height 公式；脚本导出覆盖保护；shot 名校验 + `--script/--capture` 互斥；SearchSelect 同步选中；Magic provider 行仅状态；compositing/search 按 revision 缓存；音频区按钮作用音频轨；转场动作钉 clip_id；app 单测 59。
- 证据：`docs/evidence/p2/ui/e2e.log` 89 步 exit 0、stdout 0 bytes；导出 1080×1920 7.5s、ebur128 −14.0 LUFS、range 导出 2.0s；调色预览 mean abs diff 2.034；8 张 2940×1846 PNG。

### W8 integration-parity（P1×3）
- P1 MCP 新工具 schema 与原版不符且未知参数静默丢弃 → 按 `MCPTools.swift` 重写 `set_transform/set_effects/set_speed_ramp/set_grade` 并拒绝未知参数、未消费效果列 `unsupported_effects`；P1 `add_title/add_text` 默认放 V1 裁掉主画面 → 默认选 V1 之上空闲轨/新建轨，回归测试；P1 Magic clip 级 SetMute 假成功 → audio plan 读取 clip.other["muted"] 跳过并记 note，magic REPORT 更正。
- P2：字幕 min(w,h)/1080 缩放 + reveal 整句 + highlight 颜色；合成导出音频按帧数对齐；WavGuard 前置；共享 `paths_same`（dev+ino/平台大小写）；typed eq 不回落 legacy；Magic SetLoudness 校验与顺序；MCP 小项（add_track 一步、图片时长 3600s、死代码、x/y 钳制）；文档/证据刷新。
- 证据：integration ffprobe 360×640 h264@30 72 帧 2.4s + aac 48k；ebur128 −14.0 LUFS；导出 vs 预览 mean abs diff 2.0267/255；MCP smoke 210 checks PASS；Magic 完整提示词经 Editor 导出 1080×1920 10.0s。

## 3. 合并集成适配（Leader）
- 共享 `Cargo.toml` members/Cargo.lock 冲突：保留全部新 crate（analysis/audio/render/mcp/magic）；owned_ttf_parser 钉 0.25.1。
- `Project::to_json -> Result`、`set_in_point/out_point -> Result` 的调用方适配（interaction/magic/mcp 测试与代码）。
- core typed Clip 字段适配：render adapter、magic draft（sync_typed_fields + grade/text/zoom 走 typed）、mcp 测试与生产路径。
- render `ExportOptions` 新字段适配 app 的 `export_composed`；render project.rs 纯格式冲突取 clippy-clean 版本。
- 每次合并后在合并结果上跑 `scripts/gates.sh` 全 0（e3a1013 首跑遇到一个既有 export plan 测试夹具目录并行冲突，重跑即绿，记为已知 flake）。

## 4. 已知遗留（非 P0/P1，见 FULL-PARITY §10–12）
- UI：文本样式/几何变换控件只读（editor 缺 setter）；标签页单工程；Audio Scrubbing 未接 UI；Magic provider 行仅状态；界面未加载真实 `.cube`；LUT/调色只在检查器文本输入。
- 渲染：HEVC alpha 本机 FFmpeg 解不出回退；mask/greenScreen/grain/hueSat/levels/dropShadow 仅存模型未渲染；HDR/Log 未移植；文字无 shaping；reframe 合成后单次缩放略软。
- 音频：变速为 tape 重采样；Voice Isolation 为降噪替代；AAC 过冲至 −1.0 dBFS 边界；长工程内存随 PCM 线性增长。
- 分析：无真实 whisper/CLIP 模型运行（假 CLI + loopback HTTP 契约验证）；tagger HTTP 仅 loopback。
- 平台：Linux 172 缺系统 FFmpeg/ALSA 开发包（清单在 `docs/PLATFORM.md`）；Windows 仅配置检查；DMG ad-hoc 未公证；解锁会话真上屏/音画同步实测待解锁后复测（当前会话锁屏）。
