# editroom-analysis

Offline analysis for editroom-rs: transcripts, content tags, search with
graceful degradation, contact sheets, and the verification harnesses around
them (format matrix, long-project stress).

The original Editroom app leans on Apple frameworks here: `SpeechTranscriber`
for word-timestamped transcripts (`Engine/Transcripts.swift`), Vision for
scene/object/person tags (`Engine/SceneTags.swift`) and AppKit for contact
sheets (`MCP/ContactSheet.swift`). None of those are portable. This crate
keeps the original's data shapes, matching rules and cache semantics and puts
optional local tools behind small provider traits:

| Concern | Module | Type |
| --- | --- | --- |
| Transcript data + phrase search | `transcript` | `Transcript`, `Segment`, `Word`, `search_transcript`, `TimeRange` |
| Transcript provider contract | `provider` | `Provider`, `ProviderStatus`, `TranscriptRequest`, `Outcome<T>` |
| whisper CLI provider | `whisper_cli` | `WhisperCli`, `WhisperCliConfig`, `CliFlavor`, JSON/SRT/VTT parsers |
| Cached transcript / tag services | `store` | `TranscriptStore`, `TagStore` |
| Content tags + local tagger | `tags` | `AssetTags`, `Tag`, `TagKind`, `ExternalCmdTagger`, `Tagger` |
| Degradation-aware search | `search` | `SearchIndex`, `SearchEntry`, `SearchOptions`, `SearchResponse` |
| Contact sheets | `contact_sheet` | `contact_sheet`, `ContactSheet`, `ContactSheetOptions` |
| Cache keys / JSON store | `cache` | `AssetFingerprint`, `JsonCache`, `default_cache_dir` |

No model weights live in this repository and nothing is sent off the machine.
With no whisper CLI, no model and no tagger installed, every call reports
`ProviderStatus { available: false, reason: Some(...) }` and returns
`Outcome::Unavailable` or a `degraded: true` search response — never a panic.

## Transcripts (whisper-compatible CLI)

### Installing whisper.cpp (one-time, per machine)

The provider shells out to a binary you install yourself; the model file is
your own and stays outside the repository.

1. Install whisper.cpp. Either:

   ```sh
   brew install whisper-cpp                    # macOS (Homebrew); installs `whisper-cli`
   ```

   or build it from source:

   ```sh
   git clone https://github.com/ggml-org/whisper.cpp
   cd whisper.cpp && cmake -B build && cmake --build build -j 8
   # binary: build/bin/whisper-cli  (older builds: build/bin/main)
   ```

   `whisper-ctranslate2` (`pip install whisper-ctranslate2`) and the Python
   `whisper` CLI are also recognised with their own argument presets.

2. Download a model and keep it outside this repository, e.g.:

   ```sh
   mkdir -p ~/Library/Caches/editroom-models
   sh ./models/download-ggml-model.sh base.en ~/Library/Caches/editroom-models
   # -> ~/Library/Caches/editroom-models/ggml-base.en.bin
   ```

3. Point the provider at the binary and model:

   ```sh
   export EDITROOM_WHISPER_BIN=/opt/homebrew/bin/whisper-cli     # optional if it is on PATH
   export EDITROOM_WHISPER_MODEL="$HOME/Library/Caches/editroom-models/ggml-base.en.bin"
   export EDITROOM_WHISPER_LANGUAGE=en                            # optional; default auto
   export EDITROOM_WHISPER_TIMEOUT_SECS=300                       # optional
   ```

   For the `ctranslate2` flavour (`whisper-ctranslate2`) the model is a
   CTranslate2 model **directory** (holding `model.bin`, `config.json`,
   `tokenizer.json`, `vocabulary.txt`), passed to the CLI as
   `--model_directory`; `available` and the cache key accept and hash the
   directory for that flavour (a directory is still rejected for
   whisper.cpp, which needs a model file). The openai-whisper CLI only
   takes model names, so point `analysis.whisperModel` at the cached
   `.pt` file for the identity check and pass the name in a
   `analysis.whisperArgs` template.

   Or build `WhisperCli::new(WhisperCliConfig { program, model, flavor, args, language, timeout, word_timestamps })`
   in code. `EDITROOM_WHISPER_FLAVOR` (`whisper-cpp`, `ctranslate2`,
   `openai-whisper`) overrides flavour detection and `EDITROOM_WHISPER_ARGS`
   holds extra arguments (whitespace-separated, appended after the preset); a
   list containing a whisper placeholder (`{input}`, `{model}`, `{language}`,
   `{output_dir}`, `{output_base}`) is a full argument template that replaces
   the preset. In the settings file the same
   values live under `analysis.whisper*` (see `docs/SETTINGS.md`); the
   settings file wins over the environment fallback.

### Detection and presets

`WhisperCli::discover()` (or `WhisperCli::new(WhisperCliConfig::default())`)
searches `PATH` in this order: `whisper-cli`, `whisper-ctranslate2`, `main`,
`whisper`. Generic names (`main`, `whisper`) are accepted only when their
`--help` output mentions whisper, so an unrelated `main` binary is skipped.
The flavour decides the argument template:

- **whisper.cpp**: `-m {model} -f {input} -l {language} -of {output_base} -ojf`
  (`-oj` without word timestamps; language defaults to `auto`). `-ojf` (full
  JSON) carries token-level timestamps; `t0`/`t1` are read as 10 ms units
  (with a millisecond fallback if the values only fit as ms) and merged into
  words: a token starting with whitespace begins a new word, punctuation
  attaches to the previous word.
- **whisper-ctranslate2** / **openai-whisper**:
  `{input} --model {model} --output_dir {output_dir} --output_format json --language {language}`
  plus `--word_timestamps True` when word timestamps are on; `--language` is
  omitted when no language is set (auto-detect).

A custom template may use `{input}`, `{model}`, `{language}`, `{output_dir}`,
`{output_base}`. A `{language}` token (and its preceding `-l`/`--language`
flag) is dropped when no language is set. Placeholders are expanded in one
pass, so a path containing literal `{model}` or `{input}` text is never
substituted a second time. For an explicit `WhisperCliConfig::program` the
flavour is taken from `--help` (whisper.cpp / CTranslate2 mentions) and then
from the file name; a `whisper` binary that does not mention whisper.cpp or
CTranslate2 is treated as the Python openai-whisper CLI.
`WhisperCli::new`/`discover` run that `--help` probe synchronously (3 s
timeout per candidate), so construct the provider off the UI thread.

### Input formats

whisper.cpp's CLI decodes only `wav`, `flac`, `mp3` and `ogg` itself
(miniaudio). For any other input (an `.mp4`/`.mov` video, an `.m4a`
recording, ...) the provider first decodes the audio through `editroom-media`
(FFmpeg) into a 16 kHz mono 16-bit WAV inside the private per-call work
directory and hands that WAV to the CLI, so timestamps still line up with the
source audio.

The extraction is **streamed**: the source is decoded 60 s at a time
(`editroom_media::decode_audio` per window) and appended to the WAV as it
goes; the RIFF/data sizes are patched when the last window is written. Peak
memory is one window (about 3.8 MB of f32 samples for 60 s mono, 7.7 MB
stereo, plus the WAV write buffer) no matter how long the recording is — a
60-minute 32 kbps source extracts in ~33 MiB peak RSS and ~1.4–1.7 s (loaded
machine), where decoding it whole took ~355 MiB (measured; see
`docs/evidence/p2/wave4-analysis/extract-bench.txt`). A seek to a window
start lands on the codec frame that covers it (AAC: 1024 samples = 64 ms at
16 kHz); the frame's pre-roll before the window start is trimmed (the
decoder's first frame is used only from the boundary on) so a windowed
extraction has the same samples and length as one whole decode (within one
sample at each boundary, the restarted decoder's first frame excepted); a
window whose audio starts late is filled with silence so timestamps stay
aligned. Extraction is still capped at 4 hours (longer sources are rejected
with an `invalid input` error and a stderr line; the work-dir WAV is at most
460 MB); stale `work/` directories older than 24 hours are removed when a
transcription starts. A file with no audio stream fails with a clear
`invalid input: <path> has no audio stream to transcribe` error; a file
FFmpeg cannot probe is passed to the CLI unchanged.
The ctranslate2 and openai-whisper flavours decode video themselves and
receive the original path.

**Wall-clock timeout.** `analysis.whisperTimeoutSecs` (default 300 s) is the
budget for the whole `transcribe` call: the extraction checks it before every
window and fails with `AnalysisError::Timeout` (provider
`"whisper-cli audio extraction"`, error text
`provider whisper-cli audio extraction timed out after N s and was stopped`)
without starting the CLI, and the CLI then gets whatever remains of the
budget (`provider whisper-cli timed out ...`). A transcription therefore never
runs longer than the configured limit. Values that are not a finite positive
number of seconds up to 30 days fall back to the default instead of panicking.

### Output parsing and fallbacks

Output is read from the files first (`{output_base}.json`, `{stem}.json` in
the work directory), then JSON on stdout (only when it starts with `{` or
`[`), then `{stem}.srt` and `{stem}.vtt` — a file output always wins over
stdout. `parse_whisper_json`
accepts whisper.cpp `transcription` documents (with or without tokens),
ctranslate2 / openai-whisper `segments` documents (with optional `words`), and
a bare `words` array. A segment or cue without word timing is split into words
with proportional times, so every transcript has words with times. `parse_srt`
and `parse_vtt` strip `<...>` and `{...}` markup.

### Caching and invalidation

`TranscriptStore` caches each transcript as JSON under
`<cache>/transcripts/<key>.json`. The key is a 64-bit FNV-1a hash of the
asset's path, size and modification time (seconds + nanoseconds), the
provider name and version (`WhisperCli`'s version hashes flavour, program
identity, model identity, argument template and word-timestamp setting) and
the request options (language, word timestamps). A changed file, model,
template or language is a cache miss, so stale results are never served. For
the ctranslate2 flavour the model identity is the directory's (up to two
levels of entries, sorted, capped at 64): replacing or adding a file inside
the model directory changes the key. The streaming extraction keeps the
provider version (`whisper-cli/v3/...`) because the transcript shape and the
timeline did not change; cached transcripts stay valid.
Entries are written atomically (temp file + rename); a corrupt entry is
logged on stderr and treated as a miss. The cache directory defaults to
`$EDITROOM_ANALYSIS_CACHE`, else `$XDG_CACHE_HOME/editroom-analysis`, else
`~/.cache/editroom-analysis`, else the OS temp directory. The cache has no
automatic size cap or eviction — entries accumulate per asset/provider
version; delete the cache directory (or point `EDITROOM_ANALYSIS_CACHE` at a
scratch directory) to reclaim space. Per-call whisper work directories are
created with mode `0700` on Unix and removed after the call.

### Failure and degradation behaviour

| Situation | `status()` | `TranscriptStore::transcribe()` |
| --- | --- | --- |
| No CLI found on `PATH` | `available: false`, reason says what was searched | `Outcome::Unavailable { provider, reason }` |
| CLI found, no model configured | `available: false`, reason names `EDITROOM_WHISPER_MODEL` | `Outcome::Unavailable { provider, reason }` |
| Model path does not exist | `available: false`, reason includes the path | `Outcome::Unavailable { provider, reason }` |
| CLI exits non-zero | `available: true` | `Outcome::Failed { provider, error }` (last 2 KB of stderr) |
| Extraction exceeds the timeout / a 4 h source | `available: true` | `Outcome::Failed` (`invalid input: ... is ... s long; whisper.cpp audio extraction is limited to 240 minutes`, or `provider whisper-cli audio extraction timed out after N s and was stopped`) |
| CLI exceeds timeout | `available: true` | `Outcome::Failed` (`provider whisper-cli timed out after N s and was stopped`; the child runs in its own process group and is killed with `kill -KILL -<pid>`, so shell wrappers cannot leave grandchildren behind; `AnalysisError::Timeout` from `provider.transcribe`) |
| CLI writes no usable output | `available: true` | `Outcome::Failed` naming the files looked for |
| Cache hit | — | `Outcome::Ready` without starting the CLI |

A UI annotates from `ProviderStatus` (`available`, `reason`, `version`) and
`Outcome::{value, is_unavailable, is_failed, reason}`.

Subprocess output is bounded: stdout and stderr each keep at most 4 MiB (the
tail). If a child exits while a grandchild still holds the pipes open, the
reader threads are waited for at most 1 s and then dropped (never joined), so
neither a timeout nor a lingering descendant can hang the caller.

### Search over transcripts

`Transcript` keeps the original `Transcripts.swift` semantics: `text()`,
`speech(gap)`, `sentences(gap)`, `says(phrase, typing)` (last word may be a
prefix while typing), `snippet`, `occurrences`, `words_in_range`,
`segments_in_range`. `search_transcript(&transcript, phrase, range, typing)`
returns time-stamped hits whose context is a few words either side, filtered
to an optional `TimeRange` (end-exclusive).

## Content tags and search

### Optional local tagger

`ExternalCmdTagger` is available when one of these is configured:

- `EDITROOM_TAGGER_CMD=/path/to/wrapper` — a program that prints JSON tags on
  stdout. Default arguments: `--input {input} --duration {duration} --times
  {times} --frames {frames}`. `analysis.taggerArgs` / `EDITROOM_TAGGER_ARGS`
  holds extra arguments (appended after the default template); a list
  containing a tagger placeholder (`{input}`, `{duration}`, `{times}`,
  `{frames}`) is a full template that replaces the default — e.g.
  `"--input {input} --out-json"`; `ExternalCmdTagger::command_with_args`
  builds the same backend. `{times}` is a comma-separated list of sample
  times (explicit `TagRequest::times`, or the original's evenly spread grid
  from `duration` and `frames`). Placeholder lists are per provider: a
  whisper placeholder such as `{model}` in the tagger arguments does not turn
  them into a template.
- `EDITROOM_TAGGER_URL=http://127.0.0.1:18080/tag` — a local HTTP endpoint:
  POST JSON `{"path", "duration", "times", "frames"}`, response is the same
  JSON tag document (`Content-Length` or chunked). Only plain `http://` to a
  loopback host is accepted: `localhost`, `127.0.0.0/8` or `[::1]`; any other
  host, scheme, userinfo or control/whitespace character in the URL makes the
  tagger `available: false` with a reason and `tag()` returns `Unavailable`.
  The `Host` header is rebuilt from the parsed IP and port (never copied from
  the URL), the response body is capped at 4 MiB and each chunk at 4 MiB, and
  chunked bodies are decoded as bytes before UTF-8 conversion (so a multi-byte
  character split across chunks stays intact).
- `editroom-tagger` on `PATH` (equivalent to the command form).

Accepted tag JSON: `{"tags":[...]}`, `{"labels":[...]}`, `{"results":[...]}`
or a bare array. Each item may use `name`/`label`, `confidence`/`score`/
`probability` (0..1 or 0..100), `times`/`at`, `kind`/`category`
(`scene`/`object`/`person`/`other`) and `source`. This is compatible with a
small ONNX/CLIP wrapper script; the wrapper and its model are the user's.

The repository ships one such wrapper, `scripts/analysis-clip-tagger.py`: a
CLIP ViT-B/32 zero-shot tagger over an 87-label set (places, people and
events, animals, vehicles, objects, text/logo, colour and light). Label names
follow the alias table above (the original Vision vocabulary's keys) plus
video-search staples, so everyday queries still match through aliases. Scoring
is a two-group softmax over the CLIP logits — content labels compete with
content labels and colour/light labels with colour/light — so a strong content
tag cannot squeeze `blue` or `dark` out of the list; a tag is kept when its
best frame reaches `--threshold` (content, default 0.20) or
`--attribute-threshold` (colour/light, default 0.40). Images are scored one
per ONNX call: the quantized graph quantizes activations over the whole batch
tensor, so batched scores drifted slightly with batch composition. Thresholds
and accuracy come from a 30-image labelled set (20 macOS Desktop Pictures
thumbnails + 10 synthetic images; ground truth committed under
`docs/evidence/p2/wave4-analysis/clip-labels/`, images never committed):
micro F1 0.68, macro F1 0.49, 1.57 tags per image, top-1 accuracy 0.80 at
the defaults; the full threshold sweep and per-label table are in
`docs/evidence/p2/wave4-analysis/clip-eval.txt`
(`scripts/analysis-clip-eval.py` reproduces it; `--dump-scores` prints every
label's score per frame). `scripts/analysis-clip-tagger-server.py` serves the
same model and label set over loopback HTTP for `analysis.taggerUrl`
(`POST {"path","duration","times","frames"}` → `{"tags":[...]}`, model loaded
once; `scripts/analysis-tagger-url-check.sh` runs the contract end to end).
The model weights (Xenova `clip-vit-base-patch32` ONNX) and the Python runtime
(`onnxruntime`, `tokenizers`, `numpy`, `Pillow`) stay outside the repository:

```json
{
  "analysis.taggerCmd": "/path/to/venv/bin/python",
  "analysis.taggerArgs": "scripts/analysis-clip-tagger.py --model-dir /path/to/clip-vit-base-patch32 --input {input} --duration {duration} --times {times} --frames {frames}"
}
```

For videos the wrapper samples frames with `ffmpeg` at the request's times and
tags each frame; images are tagged directly; audio-only files (ffprobe
confirms there is no video stream) get `{"tags":[]}` and exit 0. An ffprobe
failure or a video from which no frame can be extracted exits non-zero with
the reason on stderr, so the provider reports it as a failed tag call.

`AssetTags` ports the original Vision vocabulary's matching rules: `shows` /
`matching_with` with the alias table (`"door"` finds `"portal"`), singular
and stem matching, and the typing-prefix rule (multi-word queries match when
every word matches); `top(n)` sorts by confidence; duplicate tag names merge
(highest confidence, union of times). `match_tags(&AssetTags, query, typing)`
is the same matching as a pure search-result function.

Tags are cached by `TagStore` under `<cache>/tags/<key>.json` with the same
fingerprint + provider-version scheme plus request options (duration, frames,
times). The tagger version hashes the program, the argument template, the
program's size/mtime, and the identity (size/mtime, recursively up to two
levels for directories) of any non-placeholder argument that is an existing
file or directory — so pointing `analysis.taggerArgs` at a wrapper script
and a model directory invalidates cached tags when either changes.

### Degraded search

`SearchIndex::new(entries, tagger_status)` searches:

- tags (when `tagger_status.available`), through `AssetTags::matching_with`;
- the transcript (always), through `search_transcript`;
- file name / library name (always);
- metadata keywords (always).

When the tagger is unavailable the response is
`SearchResponse { degraded: true, reason: Some("<tagger reason>"),
searched_tags: false, searched_transcript: true, searched_metadata: true, .. }`
and every `SearchHit` carries `degraded: true`; tag matches are not used.
`TagRequest::sample_times()` drops non-finite entries from explicit times
(NaN/∞) and requires a finite positive duration for the default grid.
Scores: tag 100 + 10×confidence, transcript 50 (+5 per extra hit, up to 4),
file name 30, metadata 20; results are ranked and optionally limited.

## Contact sheets

`contact_sheet(path, &ContactSheetOptions)` renders a JPEG grid following
`MCP/ContactSheet.swift`: up to 12 frames, up to 4 columns (3 for 5–6 frames),
4 px gaps, dark background, each frame's time label (`0.5s`) in the corner.
The default grid is decoded in one pass with `editroom_media::filmstrip`
(FFmpeg through the shared media crate; reported times are the covering
frames' presentation timestamps); explicit `times` use one `VideoDecoder`
with sequential seeks. Frames are composed with the `image` crate. Explicit
times are clamped to `[0, duration - 0.05]` and non-finite values are
dropped. Options are clamped (`cell_width` 16..=1024, `gap` 0..=64,
`frames`/`max_frames` 1..=12, `columns` 1..=4) so the canvas cannot overflow.
A still image (PNG/JPEG) becomes a one-cell sheet with no time label, scaled
to fit the original's 768 px box. The result carries `jpeg`, `times`,
`width`, `height`, `columns`, `rows`.

## Verification harnesses

- `scripts/analysis-bench-fixtures.sh` generates the Wave 4 speech fixtures
  outside the repo: clean English/Chinese `say` clips with reference text,
  a long English clip, an English/Chinese code-switched clip, the clean clips
  mixed with pink noise 10 dB under the speech level, and 30/60-minute
  160x90 videos with looped speech as 32 kbps mono AAC.
- `scripts/analysis-extract-bench.sh` measures the long-source extraction
  (peak RSS and wall time of `real_models` with a fake whisper CLI that
  records the WAV it is handed) for 30 and 60 minutes, the wall-clock timeout
  stopping a 60-minute extraction, and — when the pre-streaming Wave 3 binary
  is still on the external disk — the same run for the "before" numbers, plus
  the `ffmpeg` CLI decode time as a reference.
- `scripts/analysis-model-bench.sh` runs whisper.cpp models (base.en, small,
  large-v3-turbo q5_0 and f16) and the `ctranslate2` flavour
  (`whisper-ctranslate2`) over the clips through the provider path, three
  runs each: cold wall time, RTF, WER/CER, peak RSS, plus one direct
  `whisper-cli` run per model/clip for whisper's internal timings and CLI-only
  RSS. TSV and summary table in `docs/evidence/p2/wave4-analysis/`.
- `scripts/analysis-tagger-url-check.sh` starts the CLIP loopback server on
  an ephemeral port and runs `real_models` through `analysis.taggerUrl`
  against it (tags, cache, search), then with the server stopped for the
  degraded outcome.
- `scripts/analysis-clip-eval.py` scores the labelled image set and sweeps
  the softmax / cosine / grouped thresholds; `scripts/analysis-clip-tagger-server.py`
  is the loopback HTTP tagger itself.
- `scripts/analysis-format-matrix.sh` (logs the tested commit's
  `git rev-parse HEAD`) runs `tests/format_matrix.rs`: creates
  MXF (MPEG-2 video and DNxHD), MKV (H.264 and HEVC), WebM (VP9/Opus), AVI
  (MPEG-4/MP3) and MOV (H.264) fixtures with the machine's ffmpeg, then
  runs `editroom_media::probe`, a decoded thumbnail and an
  `editroom_export` export through the existing crates, printing one
  `FORMAT_MATRIX ...` line per case into
  `docs/evidence/p2/analysis/format-matrix.log`.
- `scripts/analysis-stress.sh` (logs `git rev-parse HEAD`) builds
  `examples/stress.rs` in release and runs it under `/usr/bin/time -l` with
  0 clips (baseline) and 400 clips,
  writing timings and peak memory into
  `docs/evidence/p2/analysis/stress.log`.

## Dependencies and licensing

All crates are exact-pinned and already in the workspace lockfile:

- `image = 0.25.10` (MIT OR Apache-2.0; `jpeg` + `png` features) — JPEG
  encoding, still-image decoding and JPEG decoding in tests;
- `serde = 1.0.230`, `serde_json = 1.0.157` (MIT OR Apache-2.0) — cache files
  and JSON parsing, the same pins `editroom-project` and `editroom-export`
  use;
- `editroom-media` (workspace) — probe/thumbnail decode.

Dev-only: `editroom-project`, `editroom-editor`, `editroom-export`. No model
weights, no network client beyond a plain-`TcpStream` POST to a loopback
`http://` endpoint the user configures, and no GPL code.
