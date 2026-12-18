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
source audio. Extraction is capped at 4 hours (longer sources are rejected
with an `invalid input` error and a stderr line); stale `work/` directories
older than 24 hours are removed when a transcription starts. A file with no
audio stream fails with a clear `invalid input: <path> has no audio stream to
transcribe` error; a file FFmpeg cannot probe is passed to the CLI unchanged.
The ctranslate2 and openai-whisper flavours decode video themselves and
receive the original path.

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
template or language is a cache miss, so stale results are never served.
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
| CLI exceeds timeout | `available: true` | `Outcome::Failed` (the child runs in its own process group and is killed with `kill -KILL -<pid>`, so shell wrappers cannot leave grandchildren behind; `AnalysisError::Timeout` from `provider.transcribe`) |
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
CLIP ViT-B/32 zero-shot tagger over a fixed label set (scenes, objects,
people, dominant colours), configured through the settings file. The model
weights (Xenova `clip-vit-base-patch32` ONNX) and the Python runtime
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
