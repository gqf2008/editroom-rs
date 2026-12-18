# FULL-PARITY 回填说明（Wave 3 路 D — 分析真实模型）

> 供 Leader 合并后回填 `docs/FULL-PARITY.md` 的描述性说明；本路未改 `docs/FULL-PARITY.md`
> （避免与其它路冲突，checkbox 行格式未动）。证据：`docs/evidence/p2/wave3-analysis/REPORT.md`、
> `scripts/analysis-real-bench.sh`、分支 `team/analysis3d`（HEAD 含 `fix(analysis)`、`feat(analysis)`、`test(analysis)` 若干提交）。

## 建议替换/追加的描述

### §5「媒体与格式 / 性能」两条 `[x]` 的括注（只改说明，不改 `- [x]` 前缀）

- 内容搜索那行：把「未用真实 ONNX/CLIP 模型运行」改为：
  「Wave 3 D：真实 CLIP ViT-B/32 量化 ONNX（外盘 `Xenova/clip-vit-base-patch32`，MIT，模型不入库）经
  `scripts/analysis-clip-tagger.py` + `analysis.taggerCmd` 打标 `coast.jpg`/`slideshow.mp4`/`speech_video.mp4` 并搜索成功
  （evidence `p2/wave3-analysis/`）；`analysis.taggerUrl` 的真实服务未跑；App 搜索面板仍未接真实 tagger（硬编码 unavailable），
  MCP `search_media` 代码路径已用 `ExternalCmdTagger::discover()`。」
- 转写那行：把「未装真实模型运行」改为：
  「Wave 3 D：真实 whisper.cpp 1.9.6-dev + `ggml-base.en.bin` / `ggml-small.bin`（外盘，sha256 见 evidence）实跑：
  英文 WER 4.44% (base.en) / 2.22% (small)、中文 CER 0.00% (small)，RTF 0.038–0.107，
  CLI max RSS 376–852 MiB，输出 JSON/SRT/VTT；视频容器经 `editroom-media` 抽 16 kHz WAV 后转写成功；
  中文 token 拆词修复后 CJK 短语搜索命中；其它 flavor（ctranslate2/openai-whisper）未实跑。」

### §10 最终遗留矩阵

- 行「真实 whisper/CLIP 模型 | 未运行 | 框架+假 CLI/loopback HTTP 契约+降级已验证；模型不入库」
  建议改为：
  「真实 whisper/CLIP 模型 | ☑ 已实跑（Wave 3 D） | whisper.cpp + base.en/small（WER 2.22–4.44%，CER 0.00%，RTF 0.038–0.107，
  RSS 376–852 MiB）与 CLIP ViT-B/32 ONNX（真实场景标签+搜索）已用外部模型实跑（`docs/evidence/p2/wave3-analysis/REPORT.md`）；
  模型/运行库/夹具仍不入库（外盘 `/Volumes/DataExt/tmp/`，体积 94M + 757M + 170M）；降级 6 场景已实跑；
  遗留：ctranslate2/openai-whisper 未实跑、App 搜索面板未接真实 tagger、超长视频抽音频内存未压测、`taggerUrl` 未跑真实服务。」

### §11 已知不可移植 / 降级

- 「Vision 场景标签/人脸/美学 ⚠ → 本地可选模型/CLI；无模型仅关键词/元数据搜索并 UI 标注」
  可在「回退」补充：「Wave 3 D 用真实 CLIP ViT-B/32 ONNX 命令 tagger 替代（`scripts/analysis-clip-tagger.py`，
  `analysis.taggerCmd`），模型外置不入库；无模型时搜索降级为文件名/元数据/转写并标 `degraded`。」
- 「Apple Speech 转写 ⚠ → whisper.cpp 兼容 CLI；缺失时禁用并标注」
  可补充：「wave 3 D 实跑 whisper.cpp（base.en/small），视频容器自动抽音频，中英搜索均已验证；无 CLI/模型/超时/损坏模型时
  `Outcome::Unavailable/Failed` + 原因，搜索不崩。」

### §12 Wave 3 表「D 分析真实模型」行

在状态描述追加：
「已完成（`team/analysis3d`）：配置修正（`whisperArgs/taggerArgs` 额外参数语义、`whisperLanguage` 进缓存版本、视频抽音频、
CJK 拆词+搜索）、真实 whisper.cpp 基准（2 模型，英/中，WER/CER/RTF/RSS/SRT/VTT/JSON）、真实 CLIP 打标+搜索、
6 个降级场景与测试、可复现脚本 `scripts/analysis-real-bench.sh`、证据 `docs/evidence/p2/wave3-analysis/`（REPORT/machine/fixtures/bench-summary/bench-script.log/run-*/outputs/direct-*/clip-4images）。未验证：其它 whisper flavor、量化模型对比、App 面板接真实 tagger、长视频内存、taggerUrl 真实服务。」

### 新增工作流证据表行（如 Leader 需要）

| Wave 3 D | `team/analysis3d` 合并提交 | `docs/evidence/p2/wave3-analysis/` | `editroom-analysis` test 94 passed（lib 56 + 集成 38）/ clippy 0 / fmt 0 / api-snapshot 0 / dup-ledger 0；workspace `gates.sh` 待 Leader | 见 REPORT §6 未验证清单 |
