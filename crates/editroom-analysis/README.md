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
   replaces the argument template (whitespace-separated).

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
flag) is dropped when no language is set.

### Output parsing and fallbacks

Output is read from `{output_base}.json`, `{stem}.json` in the work directory,
JSON on stdout, then `{stem}.srt` and `{stem}.vtt`. `parse_whisper_json`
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
`~/.cache/editroom-analysis`, else the OS temp directory.

### Failure and degradation behaviour

| Situation | `status()` | `TranscriptStore::transcribe()` |
| --- | --- | --- |
| No CLI found on `PATH` | `available: false`, reason says what was searched | `Outcome::Unavailable { provider, reason }` |
| CLI found, no model configured | `available: false`, reason names `EDITROOM_WHISPER_MODEL` | `Outcome::Unavailable { provider, reason }` |
| Model path does not exist | `available: false`, reason includes the path | `Outcome::Unavailable { provider, reason }` |
| CLI exits non-zero | `available: true` | `Outcome::Failed { provider, error }` (last 2 KB of stderr) |
| CLI exceeds timeout | `available: true` | `Outcome::Failed` (the CLI kills the child; `AnalysisError::Timeout` from `provider.transcribe`) |
| CLI writes no usable output | `available: true` | `Outcome::Failed` naming the files looked for |
| Cache hit | — | `Outcome::Ready` without starting the CLI |

A UI annotates from `ProviderStatus` (`available`, `reason`, `version`) and
`Outcome::{value, is_unavailable, is_failed, reason}`.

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
  {times} --frames {frames}`; override the template with
  `EDITROOM_TAGGER_ARGS="--input {input} --out-json"` or
  `ExternalCmdTagger::command_with_args`. `{times}` is a comma-separated list
  of sample times (explicit `TagRequest::times`, or the original's evenly
  spread grid from `duration` and `frames`).
- `EDITROOM_TAGGER_URL=http://127.0.0.1:18080/tag` — a local HTTP endpoint:
  POST JSON `{"path", "duration", "times", "frames"}`, response is the same
  JSON tag document (`Content-Length` or chunked). Plain `http://` only.
- `editroom-tagger` on `PATH` (equivalent to the command form).

Accepted tag JSON: `{"tags":[...]}`, `{"labels":[...]}`, `{"results":[...]}`
or a bare array. Each item may use `name`/`label`, `confidence`/`score`/
`probability` (0..1 or 0..100), `times`/`at`, `kind`/`category`
(`scene`/`object`/`person`/`other`) and `source`. This is compatible with a
small ONNX/CLIP wrapper script; the wrapper and its model are the user's.

`AssetTags` ports the original Vision vocabulary's matching rules: `shows` /
`matching_with` with the alias table (`"door"` finds `"portal"`), singular
and stem matching, and the typing-prefix rule (multi-word queries match when
every word matches); `top(n)` sorts by confidence; duplicate tag names merge
(highest confidence, union of times). `match_tags(&AssetTags, query, typing)`
is the same matching as a pure search-result function.

Tags are cached by `TagStore` under `<cache>/tags/<key>.json` with the same
fingerprint + provider-version scheme plus request options (duration, frames,
times).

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
Scores: tag 100 + 10×confidence, transcript 50 (+5 per extra hit, up to 4),
file name 30, metadata 20; results are ranked and optionally limited.

## Contact sheets

`contact_sheet(path, &ContactSheetOptions)` renders a JPEG grid following
`MCP/ContactSheet.swift`: up to 12 frames, up to 4 columns (3 for 5–6 frames),
4 px gaps, dark background, each frame's time label (`0.5s`) in the corner.
Frames come from `editroom_media::thumbnail` (FFmpeg decode through the shared
media crate) and are composed with the `image` crate; times default to
`(i + 0.5) * duration / n` and explicit times are clamped to
`[0, duration - 0.05]`. A still image (PNG/JPEG) becomes a one-cell sheet with
no time label. The result carries `jpeg`, `times`, `width`, `height`,
`columns`, `rows`.

## Verification harnesses

- `scripts/analysis-format-matrix.sh` runs `tests/format_matrix.rs`: creates
  MXF (MPEG-2 video and DNxHD), MKV (H.264 and HEVC), WebM (VP9/Opus), AVI
  (MPEG-4/MP3) and MOV (H.264) fixtures with the machine's ffmpeg, then
  runs `editroom_media::probe`, a decoded thumbnail and an
  `editroom_export` export through the existing crates, printing one
  `FORMAT_MATRIX ...` line per case into
  `docs/evidence/p2/analysis/format-matrix.log`.
- `scripts/analysis-stress.sh` builds `examples/stress.rs` in release and
  runs it under `/usr/bin/time -l` with 0 clips (baseline) and 400 clips,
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
