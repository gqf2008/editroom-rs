# Wave 4 route A — notes for the Leader's backfill

> This file is the route's proposal for files outside its ownership
> (`docs/FULL-PARITY.md`, `docs/SETTINGS.md`). Nothing here has been applied
> to those files. Numbers cited are from
> `docs/evidence/p2/wave4-analysis/REPORT.md` and the evidence in this
> directory.

## 1. `docs/FULL-PARITY.md` §10 "真实模型覆盖" row — suggested replacement

Old row:

> | 真实模型覆盖 | 部分 | 仅 whisper.cpp flavor + base.en/small 两模型、单次运行 cold 波动 ±30–50%；CLIP 固定 38 标签、非校准、未评准确率、`taggerUrl` 未实跑；App 搜索面板 tagger 硬编码 unavailable；抽音频 4h 上限无墙钟超时 |

Suggested replacement:

> | 真实模型覆盖 | 部分（Wave 4 A 已补四项，App 搜索面板接线归 U） | whisper.cpp 4 个模型（base.en、small、large-v3-turbo-q5_0、large-v3-turbo）与第二种 flavor `ctranslate2`（whisper-ctranslate2 0.5.9 + CT2 small，实跑；`--model_directory` 修正）；英文/中文/中英混说/10 dB 噪声片段 ×3 次运行（WER/CER、RTF、RSS 波动，见 `p2/wave4-analysis/model-bench.txt`）；抽音频改为 60 s 窗口流式 WAV（60 min 峰值 RSS 32.7 MiB vs 旧 355.1 MiB；跨 AAC 帧的窗口边界裁掉 pre-roll，与整段解码同长，见 `p2/wave4-analysis/REPORT.md` §2）且 `analysis.whisperTimeoutSecs` 成为整次调用墙钟预算；CLIP 标签 38→87、分组 softmax（内容标签与颜色/光线标签分开评分）+ 30 图标注集评估（micro F1 0.68、top-1 0.80；阈值 content 0.20 / attribute 0.40）；`analysis.taggerUrl` 用真实本地回环 CLIP 服务实跑（7 素材、阈值与 CLI 一致、关服降级连接拒绝）；**未做**：medium 模型未测、openai-whisper flavor 未实跑、CLIP 物体类/人脸/美学未评（原版 Vision）、App 搜索面板 tagger 接线（U）、Windows 实机、真实外网/WAL 端到端未测（页面内既有「未验证」） |

## 2. `docs/SETTINGS.md` — suggested text changes (Route U owns the file)

`analysis.whisperTimeoutSecs` (line 44 of `docs/SETTINGS.md`), current:

> `| analysis.whisperTimeoutSecs | f64 | 300 | 数字 | whisper 单次调用超时（秒） |`

Suggested:

> `| analysis.whisperTimeoutSecs | f64 | 300 | 数字 | whisper 单次转写墙钟预算（秒）：含视频/容器抽音频（每 60 s 窗口前检查，超限报 "audio extraction timed out"）与 CLI 运行（拿剩余预算）；非有限正数或 >30 天一概回退默认 300 |`

`analysis.whisperModel` (line 36), current:

> `| analysis.whisperModel | string | `""` | 文本 | 模型路径；空=程序默认；模型不入库 |`

Suggested:

> `| analysis.whisperModel | string | `""` | 文本 | 模型路径；`whisperFlavor=ctranslate2` 时填 CTranslate2 模型目录（含 `model.bin`，经 `--model_directory` 传入，目录内容参与缓存键）；空=程序默认；模型不入库 |`

`analysis.whisperFlavor` (line 42) — optional addition after the existing text:
`ctranslate2` 预设传 `--model_directory {model}`（whisper-ctranslate2 0.5.9 的 `--model` 只收模型名）；`openai` 预设仍传 `--model {model}`（该 CLI 只收名称，需在 `analysis.whisperArgs` 写完整模板，`whisperModel` 指向已缓存的 `.pt` 作为身份）。
`analysis.taggerArgs` (line 39) — no key change; the CLIP wrapper now has `--threshold` (content, default 0.20) and `--attribute-threshold` (colour/light, default 0.40), and `analysis.taggerUrl` may point at `scripts/analysis-clip-tagger-server.py` (loopback only).

No new `analysis.*` key was added, so `crates/editroom-settings/src/keys.rs` and its tests are unchanged.

## 3. `docs/FULL-PARITY.md` §11 rows — optional wording

- "Vision 场景标签/人脸/美学": the local CLIP path is now an 87-label
  grouped-softmax tagger with a 30-image accuracy evaluation and a loopback
  HTTP server; 人脸/美学 still not ported.
- "Apple Speech 转写": whisper.cpp (4 models measured) and the ctranslate2
  flavour (whisper-ctranslate2) both run for real; long sources stream their
  audio extraction and respect the wall-clock timeout.

## 4. Wave 3 REPORT §6 limitations this route closes

- §6.1 "其它 flavor 未实跑": ctranslate2 now runs for real with
  whisper-ctranslate2 0.5.9; the preset had to be fixed (`--model` →
  `--model_directory`); openai-whisper stays untested (needs torch; its CLI
  only accepts model names).
- §6.2 "仅 2 个 whisper 模型": base.en, small, large-v3-turbo-q5_0 and
  large-v3-turbo f16 measured (see model-bench.txt).
- §6.3 "基准是单次运行": three runs per model/clip, min/median/max in the
  summary table; the load average at the start of every model batch is
  recorded in model-bench.txt.
- §6.4 "CLIP 未评准确率": 30-image labelled set + threshold sweep.
- §6.5 "taggerUrl 未用真实服务实跑": done (tagger-url.txt).
- §6.8 "抽音频整段解码、无墙钟超时": streamed + wall-clock budget; windowed
  extraction matches a whole decode across AAC frame boundaries (media fix,
  see REPORT §2.1).
- §6.12 "0.0 s timeout message": sub-10 s limits now print two decimals.
