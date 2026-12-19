# Wave 4 render (route R) — report

Branch `team/render-parity4` (worktree `.worktrees/render4`, based on main
`6b4c2c2`). Scope: reversed-clip buffer coverage (HEVC, preview playback,
cross-platform spill discovery, multi-fixture benchmark), Apple Log explicit
conversion (ported from `Editroom/Engine/SourceColor.swift`), complex-script
shaping verification against CoreText, HDR project output feasibility.

Machine: Apple M4 (10 cores, 16 GB), macOS 27.2, Rust 1.100.0, FFmpeg 8.1
(Homebrew, GPL build — test fixture generator / subprocess only, never
linked). The machine was shared with other Wave 4 worktrees (load average
20–35 observed during the release build; the benchmark ran with no compile
in this worktree, shared machine load noted in §1(d)).

## 1. Reversed-clip buffer coverage

### (a) Non-alpha HEVC uses the prefetch buffer

- `crates/editroom-render/src/media.rs` (`ensure_slot`): a plain HEVC stream
  (no alpha pixel format, no alpha side data) is classified by the **pixel
  format FFmpeg's decoder actually outputs** (`alpha::decoder_output_pix_fmt`:
  `ffmpeg -i <file> -map 0:v:0 -frames:v 1 -f null -` prints the decoded
  output stream as `yuva420p` for Apple HEVC-with-alpha and `yuv420p` for
  ordinary HEVC — ffprobe reports both as `yuv420p`, no side data). Having
  an alpha plane keeps the alpha FFmpeg pipe path unconditionally; an opaque
  decoder output takes the regular `VideoDecoder`, and `ReverseStore` when
  reversed. Pixel values are **not** used: an alpha stream may start with a
  fully opaque frame (title/overlay fade-in) and still carry alpha later.
  A failed probe stays on the conservative alpha path. The result is cached
  process-wide per (absolute path, size, mtime) — 128-entry bounded cache —
  so preview revisions do not spawn ffmpeg again for the same file.
- Notes: opaque HEVC records `"<id>: HEVC stream decoded opaque (yuv420p
  decoder output, no alpha plane); using the reversed-clip prefetch buffer"`
  (or "the regular decoder" when forward); alpha-plane HEVC records the
  alpha pipe note (`"HEVC decoder output has an alpha plane (yuva420p); using
  the alpha pipe path"`).
- Tests: `media::tests::opaque_hevc_uses_the_regular_decoder_and_the_reverse_prefetch_buffer`
  (libx265 fixture; forward byte-identical to a direct decoder, reversed
  store built once, lookups byte-identical to direct seeks, no alpha
  fallback note), `media::tests::hevc_with_an_alpha_plane_stays_on_the_alpha_pipe_path`
  (`hevc_videotoolbox -pix_fmt ayuv -alpha_quality 0.75`: transparency
  kept, `reverse_builds == 0`) and the regression
  `media::tests::hevc_alpha_with_an_opaque_first_frame_stays_on_the_alpha_pipe_path`
  (frame 0 alpha 255, frame 0.3 s alpha 128: first frame opaque, later frame
  still transparent, `reverse_builds == 0`).
- Alpha layers (ProRes 4444, HEVC alpha, any `yuva*`/RGBA format) keep the
  old per-frame FFmpeg pipe path and are never buffered, because the
  buffered path reads through `editroom-media::VideoDecoder`, which does
  not expose the alpha plane.

### (b) Preview playback reuses one buffered provider per revision

- `crates/editroom-app/src/backend/preview_worker.rs`: `CachedRender` now
  owns a `MediaProvider` created with `ReverseBufferConfig::preview()`
  (`crates/editroom-render/src/reverse.rs`: 128 MiB in memory, `spill_dir:
  None` — preview never writes spill files). The provider (per-layer
  decoders and reversed-clip prefetch stores) is reused for every frame of
  one document revision; replacing the `CachedRender` on a revision change
  drops it (and its prefetched frames). Over-budget reversed clips fail the
  memory-only build, record the existing "reverse buffer unavailable …"
  note and fall back to per-frame backward seek. The 128 MiB budget is **per
  reversed layer** (one `ReverseStore` each; several reversed layers add
  up): at 1080p one BGRA frame is 8,294,400 bytes, so 128 MiB holds about 15
  frames (0.5 s at 30 fps / 0.64 s at 24 fps) — a common 2 s 1080p reversed
  preview clip exceeds it and falls back to per-frame decoding.
- Tests: `preview_worker::tests::compose_reuses_one_memory_only_provider_per_revision_and_drops_it_on_change`
  (three frames of one revision build one provider; the config equals
  `ReverseBufferConfig::preview()` with no spill dir; a revision change
  builds a second provider), plus behavior tests with real reversed clips:
  `compose_builds_the_reverse_buffer_once_per_revision_for_a_reversed_clip`
  (reversed frame order, `reverse_builds() == 1` across two frames of one
  revision, a fresh provider on a new revision) and
  `compose_over_budget_reversed_clip_records_the_fallback_note_and_still_renders`
  (1080p 1 s clip: store build attempted, "reverse buffer unavailable …
  memory budget" note recorded, no spill, the frame still renders).
- `crates/editroom-editor/src/preview.rs` (editor still/scrub preview)
  keeps `ReverseBufferConfig::disabled()`: `MediaProvider` owns ffmpeg-next
  input contexts and is not `Send`, while `Editor` must remain `Send` for
  the MCP worker, so the provider cannot be cached on `Editor`; a buffered
  store rebuilt per call would decode the clip on every frame. The comment
  in `preview.rs` says this. Playback compositing goes through the app
  preview worker, which is the path that reuses the provider.

### (c) Cross-platform spill directory discovery

`crates/editroom-render/src/reverse.rs` (`platform_spill_candidates`,
`parse_proc_mount_candidates`, `windows_spill_candidates`,
`pick_spill_candidate`, `find_external_spill_dir`):

- Every candidate is `<mount>/tmp` only — never a volume root, drive root or
  mount root (the directory is created on demand by the selection probe /
  `SpillGuard::create`).
- macOS: `/Volumes/<name>/tmp` for each mounted volume (`is_external`
  device-id check still filters the boot volume).
- Linux: `/media/*/tmp`, `/mnt/*/tmp`, `/run/media/*/tmp` (and one extra
  level under `/media` and `/run/media` for `/run/media/<user>/<volume>`),
  plus `/proc/mounts` entries that are removable-media mounts under
  `/media`, `/run/media` or `/mnt` backed by a block device, or shared / VM
  filesystems (`virtiofs`, `9p`, `nfs`, `nfs4`, `cifs`, `smb3`). Internal
  partitions mounted at `/home`, `/var`, `/usr`, `/opt`, `/etc`, `/srv`,
  `/data`, ... and the kernel/system directories are excluded; pseudo
  filesystems are skipped; octal escapes (`\040`, ...) are decoded.
- Windows: every drive except the system drive (`SystemDrive`, `C:`
  default), candidate `X:\tmp` only; `is_external` compares drive letters.
- Selection tries candidates in order: the nearest existing ancestor must
  be on an external volume, the directory is created if needed, and an
  actual create-new probe file write proves writability (a read-only mount
  or unwritable directory falls through to the next candidate instead of
  failing the whole search). None found: returns `None` (memory-only) and
  logs once to stderr (`log_no_external_spill_dir_once`).
- Tests: `proc_mount_parser_finds_external_media_mounts_and_skips_internal_partitions`,
  `windows_candidates_use_only_the_drive_tmp_dir_and_skip_the_system_drive`,
  `candidate_selection_creates_tmp_dirs_and_falls_through_unwritable_ones`.
- Not run on Linux/Windows machines: only the pure parsers/selection are
  unit-tested here.

### (d) Multi-fixture benchmark and pixel consistency

`crates/editroom-render/examples/reverse_bench.rs` runs a default suite of
four fixtures (generated with ffmpeg in the work dir; libx265 for the HEVC
fixture, test data only): 1280×720 30 fps 60 f H.264, 1920×1080 24 fps 48 f
H.264, 640×360 30 fps 180 f H.264, 1280×720 30 fps 60 f HEVC. Each case
prints one JSON line per fixture and compares every lookup with the direct
backward-seek baseline byte-for-byte (`pixel_matches_baseline`).

Reproduce (release build, no compile running during the run):

```sh
cargo build --release -p editroom-render --example reverse_bench -j 2
/Volumes/DataExt/tmp/cargo-targets/render4-81b83e3c/release/examples/reverse_bench \
    --work-dir /Volumes/DataExt/tmp/wave4-render/bench \
    --spill-dir /Volumes/DataExt/tmp/wave4-render/spill
```

The worktree's target directory is `/Volumes/DataExt/tmp/cargo-targets/render4-81b83e3c`;
the binary path is printed by `cargo build`. Raw output:
`reverse_bench.log` in this directory; the command line and load note are
its first comment lines.

Benchmark run (release build, no compile in this worktree; shared host load
5.3 / 8.9 / 13.6 at start and 5.9 / 8.9 / 13.6 at end — other Wave 4
worktrees were active on the machine; earlier runs at load 14–27 gave
higher absolute times, see below):

| fixture | case | direct seek ms | build ms | lookup total ms (mean) | pixels == baseline |
| --- | --- | ---: | ---: | ---: | --- |
| H.264 1280×720@30 60 f (2.0 s) | memory | 582.0 | 46.7 | 21.7 (0.361) | 60/60 |
| | spill (16 MiB) | | 223.8 | 19.2 (0.321) | 60/60 (56 spilled, 206,438,400 B) |
| H.264 1920×1080@24 48 f (2.0 s) | memory | 856.4 | 91.8 | 23.8 (0.496) | 48/48 |
| | spill (16 MiB) | | 691.8 | 38.4 (0.801) | 48/48 (46 spilled, 381,542,400 B) |
| H.264 640×360@30 180 f (6.0 s) | memory | 762.3 | 44.5 | 13.5 (0.075) | 180/180 |
| | spill (16 MiB) | | 177.6 | 17.2 (0.096) | 180/180 (162 spilled, 149,299,200 B) |
| HEVC 1280×720@30 60 f (2.0 s) | memory | 1288.7 | 57.1 | 17.3 (0.289) | 60/60 |
| | spill (16 MiB) | | 232.0 | 22.2 (0.369) | 60/60 (56 spilled, 206,438,400 B) |

Reading (end-to-end = build + all lookups vs direct backward seek; per-frame
lookup ratios are shown separately in the JSON): 720p30 60 f direct 582.0 ms,
memory 46.7 + 21.7 = 68.4 ms (≈8.5×), spill 223.8 + 19.2 = 243.0 ms (≈2.4×);
1080p24 48 f direct 856.4 ms, memory 91.8 + 23.8 = 115.6 ms (≈7.4×), spill
691.8 + 38.4 = 730.2 ms (≈1.2×; this spill run was an outlier — an earlier
run at higher load had 428.1 + 36.6 = 464.7 ms); 360p30 180 f direct 762.3
ms, memory 44.5 + 13.5 = 58.0 ms (≈13.1×), spill 177.6 + 17.2 = 194.8 ms
(≈3.9×); HEVC 720p30 60 f direct 1288.7 ms, memory 57.1 + 17.3 = 74.4 ms
(≈17.3×), spill 232.0 + 22.2 = 254.2 ms (≈5.1×). Every lookup is
byte-identical to the direct seek baseline (60/60, 48/48, 180/180, 60/60).
The spill file is removed on drop (the directory is empty after the run).
Memory budgets are all frame bytes + 4 MiB; spill cases use 16 MiB. Earlier
runs on the shared machine (load 14–27) gave direct 437.7–2280.9 ms and
1080p memory lookups 0.50–3.35 ms; the table is the logged run
(`reverse_bench.log`).

Findings from this benchmark:

- **Index ordering (defensive):** `VideoDecoder::next_frame` goes through
  `avcodec_receive_frame`, so libavcodec reorders B-frames internally and
  delivers presentation order; the `ReverseStore` index is still sorted by
  pts as a defensive guard for non-monotonic timestamps, and a frame whose
  pts is past `window.1` stops the decode without being stored (no 1 s
  reorder guard, no store-then-drop). Test
  `reverse::tests::reverse_buffer_sorts_frames_by_pts_for_streams_with_b_frames`
  (libx264 `-bf 3`, clipped window 0..1 s, byte identity with direct seeks)
  exercises a B-frame stream and the clipped window.
- **Open-GOP HEVC and direct seek (reported, outside route R's files):**
  the first HEVC run matched 56/60; diagnostics showed that for targets
  0.8833–0.9833 (just before the keyframe at 1.0) a fresh direct decoder
  returned the frame with pts 1.0 (both the reused and a fresh
  `VideoDecoder`), while the buffered path returned the frame covering the
  target. With the default libx265 open-GOP fixture, the per-frame direct seek
  (`editroom-media` `VideoDecoder::seek`/`frame_at`, `video.rs:232`, `:289`)
  returned the frame at pts 1.0 for targets 0.8833–0.9833 (the CRA's leading
  B-frames are skipped because avformat's keyframe index seeks by dts),
  while the buffered path returned the true frame (sequential decode). The
  committed HEVC fixture uses `open-gop=0` (closed GOP) so the direct-seek
  parity comparison is well-defined; the open-GOP case is a separate
  VideoDecoder limitation for the Leader to route to that crate's owner.

Pixel-consistency regression (buffered path byte-identical to direct seek):
`media::tests::opaque_hevc_uses_the_regular_decoder_and_the_reverse_prefetch_buffer`
(HEVC), `media::tests::reversed_outside_the_window_uses_the_fallback_decoder_for_the_exact_frame`
(H.264 out-of-window fallback), plus `pixel_matches_baseline == lookups` for
every fixture/case in the benchmark.

## 2. Apple Log explicit conversion

Ported from the read-only original `Editroom/Engine/SourceColor.swift`:

- **Curve** (`SourceColor.decode`, constants R0 = -0.05641088, Rt = 0.01,
  c = 47.28711236, b = 0.00964052, g = 0.08550479, be = 0.69336945;
  Pt = c·(Rt − R0)²): `v >= Pt -> 2^((v − be)/g) − b`;
  `0 < v < Pt -> sqrt(v/c) + R0`; `v <= 0 -> R0`. Apple Log and Apple Log 2
  share the curve.
- **Primaries**: Rec.2020 → Rec.709 for Apple Log (the existing matrix,
  equal to the original's computed matrix to 12 decimals); Apple Wide Gamut
  → Rec.709 for Apple Log 2 (computed the same CIE way from the original's
  primaries `(0.725, 0.301)`, `(0.221, 0.814)`, `(0.068, -0.076)` and D65;
  embedded as `WIDE_GAMUT_TO_709`). Negative channels clamp to 0.
- **Log camera** (`LogCamera`, the original `SourceColor.Camera`): for a
  graded Log clip the grade's Exposure (stops), Temperature
  (`2^(±temperature/50·0.5)` channel gains) and Highlights recovery
  (`recover = clamp(-highlightsLevel, 0, 100)/100`, bending everything
  above 0.6 with `x = log2(p/0.6)`, `soft = log2(1 + 2^(2x))/2`,
  `scale = 0.6·2^(x − 0.8·recover·soft)/p`) run in linear light after the
  primaries matrix. Like the original `ColorGrade.cube(for:log:)`, the
  compositor zeroes the grade's Exposure and Temperature for Log layers
  (the camera bakes them into the source cube) and keeps the rest of the
  grade (`crates/editroom-render/src/compositor.rs`). Bake cache key is
  `(SourceColor, LogCamera bits)`.
- **Roll-off / encode**: Log clips roll off at the SDR knee 0.9 (not the
  HDR knee 0.85) and encode with Rec.709; no HDR compression/desaturation.
- **Log `.cube` looks (`look_is_log` / `keepsLog`)**: when a Log clip's
  grade has a `.cube` look (not a built-in look) and `look_is_log` is set
  (grade not off), the source conversion is skipped (the Log pixels go
  straight into the Log `.cube`), the camera is neutral and the grade keeps
  its Exposure/Temperature — the original
  `MediaStore.color(for:)` / `ColorGrade.cube(for:log:)` behaviour
  (`compositor::layer_keeps_log`, test
  `compositor::tests::keeps_log_cube_look_skips_source_conversion_and_keeps_grade_exposure`).
  Built-in looks never keep Log.
- Explicit `other.sourceColor = "appleLog"` / `"appleLog2"` is therefore
  converted (previously an "unsupported" note and pass-through pixels);
  `is_supported()` is true for every variant and `unsupported_reason()` is
  always `None` (kept for API compatibility).

Verification against the original generator clip (`Editroom/scripts/make-test-clip.swift
applelog hevc10 320 180 10 0.5`, `swiftc -O` on the external disk; raw JSON
in `apple_log_evidence.log`, ffprobe metadata in `ffprobe.txt`):

- `apple_log_auto_detect`: detected **standard** (the probe cannot see the
  LogTransferFunction tag; explicit `sourceColor` is required).
- Patch results (decoded log RGB at 8-bit BGRA -> `convert_rgb` -> expected
  Rec.709 from the original formula; `max_diff` is the worst of direct and
  baked cube, in 0..1 and 0..255):

| patch | decoded log RGB | converted Rec.709 | baked cube | expected Rec.709 | max diff /255 |
| --- | --- | --- | --- | --- | ---: |
| grey118 | 0.4824 | 0.3976 | 0.3960–0.3981 | 0.4105 | 3.69 |
| white235 | 0.6627 | 0.8784 | 0.8659–0.8694 | 0.9120 | 11.76 |
| red | 0.5686, 0.3569, 0.2902 | 0.7430, 0.0847, 0.0890 | 0.7436, 0.0825, 0.0884 | 0.7595, 0.0951, 0.0951 | 4.20 |
| green | 0.4627, 0.5686, 0.3843 | 0.1162, 0.6142, 0.1658 | 0.1207, 0.6149, 0.1646 | 0.0951, 0.6303, 0.1737 | 6.53 |
| blue | 0.3529, 0.3412, 0.6078 | 0.1109, 0.1691, 0.7357 | 0.1060, 0.1689, 0.7371 | 0.0951, 0.1737, 0.7595 | 6.05 |
| skin | 0.6314, 0.5882, 0.4824 | 0.8555, 0.6259, 0.3528 | 0.8541, 0.6252, 0.3523 | 0.8639, 0.6388, 0.3565 | 3.48 |

- Summary: 6 patches, max diff 0.0461 (11.76/255) on the white patch. The
  conversion math itself matches the original formula to 1e-5 (golden unit
  tests); the end-to-end clip difference comes from the decode path: the
  clip is 10-bit HEVC `yuv420p10le`, and `decode_single_frame` goes through
  ffmpeg to 8-bit BGRA. White235 is the worst case: its 10-bit Y code 653
  maps to (653−64)/876 = 0.6724 by the format's range, the generator wrote
  0.6719, while ffmpeg's BGRA output is 169/255 = 0.6627 — a 0.0092 gap of
  which 8-bit quantisation accounts for at most 1/255 ≈ 0.0039; the rest is
  ffmpeg's YUV→RGB conversion (video-range scaling and the BT.2020 matrix,
  swscale). The 33³ baked cube adds ~0.005–0.012 interpolation error. The
  raw pass-through value (0.4824) differs strongly from the expected SDR
  0.4105, confirming the conversion is applied.

Golden values in the unit tests (computed independently from the original
formulas): the six generator patches convert to Rec.709 `[0.410484 …]`
(grey 118), `[0.912030 …]` (white 235), `[0.759466, 0.095099, 0.095099]`
(red), `[0.095099, 0.630270, 0.173741]` (green), `[0.095099, 0.173741,
0.759466]` (blue), `[0.863884, 0.638834, 0.356524]` (skin); encoded 0.5
grey -> 0.432370; Apple Log 2 sample (0.5, 0.35, 0.2) -> `[0.550643,
0.165184, 0.0]`; Log camera exposure +1 on grey 0.5 -> 0.626873,
temperature +25 -> `[0.475464, 0.432370, 0.392509]`, recovery 1.0 -> mid
0.422489 / bright 0.67→0.732001.

Tests: `source_color::tests::apple_log_decode_inverts_the_published_curve`,
`apple_log_conversion_matches_the_original_generator_patches`,
`apple_log2_uses_the_wide_gamut_matrix_and_log_camera`,
`baked_cube_matches_direct_conversion_including_log`,
`bake_is_cached_per_source_color_and_camera`,
`compositor::tests::hdr_and_apple_log_source_colours_convert_before_grade`.

**Automatic detection is still not supported.** `ffprobe 8.1` on the
original generator's `applelog.mov` reports `color_transfer=bt709`,
`color_primaries=bt2020`, `color_space=bt2020nc`, no `side_data_list`
(`ffprobe.txt`); the QuickTime `kCVImageBufferLogTransferFunctionKey`
attachment is not exposed through this pipeline. `probe_source_color`
therefore detects `standard`; the document must set `other.sourceColor`
explicitly. (`SourceColor::from_metadata` still recognises a log tag if a
future probe exposes one.)

## 3. Complex text shaping verification

Reference: CoreText (`CTFontCreateWithGraphicsFont` on face 0 of the same
font file, 100 px, `CTLineCreateWithAttributedString` +
`CTRunGetGlyphs/Positions/Advances/StringIndices`). Helper source and raw
output: `ctshape.swift`, `coretext_shaping.log`; our Rust shaping output:
`shaping_rust.log` (from
`cargo test -p editroom-render --lib text::tests:: -- --nocapture`).
HarfBuzz 8.x (`hb-shape`) was used as a third opinion where swash differed.

### Bugs found and fixed in `crates/editroom-render/src/text.rs`

1. **Script was chosen per font segment, from the segment's first
   non-Common character** (`run_script`): a font covering two scripts shaped
   the whole segment with the first script. Now `effective_scripts`
   resolves every character's script (Common/Inherited/Unknown join the
   surrounding explicit script; leading ones take the first explicit
   script) and `shape_line` splits runs at script changes as well as font
   changes.
2. **Only characters with a non-zero combining class followed the base
   font**: ZWJ/ZWNJ, variation selectors, format controls and spacing marks
   (Mc, e.g. Indic vowel signs, combining class 0) were looked up in the
   fallback chain on their own and could land in Helvetica/Arial, splitting
   a syllable across fonts and shapers. `follows_previous_font` now keeps
   all marks/format controls with the previous character's font.
3. **Multi-glyph clusters were laid out at one pen position**: the
   rasteriser placed every glyph of a cluster at `pen + g.x` and advanced
   the pen once by the cluster's total advance. Swash positions each glyph
   relative to the pen at that glyph and advances the pen by each glyph's
   own `advance` (marks carry 0). With the old code Devanagari `नमस्ते`
   placed the vowel sign 96.9 px too far left (`x = 101.7` instead of
   `198.6`), Khmer coengs stacked at `x = 0` instead of `90.5`, etc.
   `ShapedGlyph` now carries `advance`; `text_frame` and the test helper
   advance per glyph.
4. **No complex-script system fonts were in the fallback chain**: on macOS
   the chain went Helvetica → Arial → Arial Unicode → CJK fonts. Script
   specific fonts for the scripts present in the text are now inserted
   before the broad-coverage fallbacks (`script_font_paths`): Devanagari
   Sangam MN, Gujarati Sangam MN, Gurmukhi Sangam MN, Khmer MN, Kannada
   Sangam MN / NotoSansKannada, Tamil Sangam MN, Myanmar Sangam MN (plus
   Telugu/Malayalam/Bengali/Sinhala/Oriya/Tibetan/Thai paths, and common
   Linux Noto paths).

### CoreText parity result (glyph ids + pen positions match)

Exactly matching CoreText (glyph ids and x within 0.6 px at 100 px):
Devanagari `नमस्ते` [155,161,1077,1283], `कि` [1292,136] (i-matra reordered
before the consonant), `क्ष` [391] (conjunct), `र्क` [136,1257] (reph),
`हिन्दी` [1292,172,957,1221]; Gujarati `નમસ્તે`, `કિ`, `ક્ષ`; Gurmukhi
`ਕਿ`; Tamil `வணக்கம்`, `கி`, `கொ` [1229,445,1225] (split vowel sign);
Khmer `សួស្តី` [144,583,144,240,578] (coeng reordering); Myanmar
`မင်္ဂလာပါ` and `ကျ`. Joiner/spacing-mark fonts are covered by
`joiners_and_spacing_marks_stay_in_the_base_font_segment`.

### Known swash 0.2.11 differences (tested and documented, not fixable here)

- **Gurmukhi `ਨਮਸਤੇ`**: CoreText and HarfBuzz both merge `ਤ + ੇ` into the
  precomposed glyph 206 (`gur_ta.ee`) at x = 181.20 (width 236.72). Swash
  leaves two glyphs `[145, 217]` at x = 181.20 / 236.72 with the same total
  advance 236.72. Leading glyphs, cluster start and width match CoreText.
- **Kannada `ನಮಸ್ಕಾರ`**: CoreText and HarfBuzz agree on
  `[154,159,316,528,246,161]` at x `[0,73.05,179.69,253.32,299.46,314.11]`
  (glyph 528 `matra_aa.comb` at 253.32 with advance 46.14, glyph 246
  `ka.vattu` at 299.46 with advance 14.65); swash 0.2.11 keeps the same
  glyph set and total advance but orders the two glyphs swapped:
  `[154,159,316,246,528,161]` with 246 at 253.32 (advance 14.65) and 528 at
  267.97 (advance 46.14) — glyph 528 moves +14.65 px and glyph 246 moves
  −46.14 px, a clearly visible displacement.
- **Kannada `ಕಿ`**: CoreText emits `[321, 561]` where 561 is a zero-advance
  blank; swash emits only 321 (same advance 61.87).

### Test portability

The CoreText golden comparisons are `#[cfg(target_os = "macos")]` and
resolve their font files through `script_font_candidates`; a missing font
prints a skip line instead of failing. The joiner/mark test finds a primary
font without Devanagari glyphs among `available_font_paths()` and skips if no
suitable pair exists. `scripts_are_resolved_per_character_before_splitting_runs`
is font-free.

### Still unsupported / unverified

- Line breaking/wrapping (unchanged: no wrapping in the layout).
- Cluster-level font fallback with swash's `CharCluster` status (font
  fallback is still per base character; emoji ZWJ sequences, modifier
  sequences and fonts whose cmap lacks a component are not handled at
  cluster level).
- TTC face index is still 0; faces other than face 0 are not selectable.
- Script fonts added for Telugu, Malayalam, Bengali, Sinhala, Oriya,
  Tibetan, Thai were not compared with CoreText here; complex-script
  fonts/fallback on Linux and Windows were not run on those OSes.
- Two swash shaping differences listed above remain.

## 4. HDR project output feasibility

**Conclusion: feasible as a dedicated workstream, not as a small patch; do
not claim HDR project output until the compositor works in 10-bit/float and
the export encoder is HEVC Main10 with Rec.2020/HLG tags. The minimal
vertical slice is a one-layer HLG passthrough / SDR-to-HLG conversion
exported as HEVC Main10 HLG with the right colour tags.**

Current state in this repo:

- `project.hdr: Option<bool>` exists (`crates/editroom-project/src/project.rs:73`,
  set by `ops.rs`); the editor composed export rejects `hdr = true`
  (`crates/editroom-editor/src/composed.rs:331`, "the composed export
  writes SDR Rec.709 only") and `crates/editroom-export/src/plan.rs` also
  rejects it.
- The compositor works on 8-bit BGRA (`frame::Frame` is BGRA bytes, one
  `u32` per pixel; grades/effects/LUTs apply on bytes/f32 per pixel);
  HDR/Log sources are converted to SDR Rec.709 before grading.
  `crates/editroom-render/src/export.rs` pipes `rawvideo -pix_fmt bgra` to
  ffmpeg and its allowed encoders are `h264_videotoolbox` / `libopenh264` /
  `libvpx*` with `-pix_fmt yuv420p` and no colour tags
  (`-color_primaries/-color_trc/-colorspace`).
- Original behaviour (`Engine/Exporter.swift:452–490`,
  `CompositionBuilder.swift:112–114`, `TimelineCompositor.tag`): an HDR
  project composes in HLG Rec.2020 (half-float 64RGBAHalf for playback,
  10-bit 4:2:0 HLG for export). HDR clips stay HLG (PQ converted to HLG on
  read), SDR clips are converted Rec.709 → HLG Rec.2020, Log clips are
  converted to SDR then into the HLG output; export is 10-bit HEVC Main10
  (H.264 is never used), colour properties Rec.2020 primaries / ITU-R 2100
  HLG transfer / Rec.2020 matrix; frames are tagged before the encoder so
  it does not convert a second time.
- What the original does *not* do: it maps Rec.709-limited content into HLG
  rather than running a scene-linear ACES-style pipeline; the SDR-white to
  HLG diffuse-white (75 %, BT.2408) relationship is the key constant to
  calibrate.

Minimal viable path (ordered; each step independently testable):

1. **Working space / frame format**: add a 16-bit-per-channel or f32 HLG
   Rec.2020 frame path to the compositor (or a separate `HdrFrame`). 8-bit
   BGRA cannot carry HLG highlights (diffuse white at 75 %, peak plus
   headroom) without clipping/banding — the original uses half-float
   playback and 10-bit export for this reason. This is the largest change:
   `frame`, `blend`, `color`, `effects`, `lut`, `transition`, `compositor`,
   `media` decoders and `export` all touch 8-bit BGRA today. Memory at 4K:
   RGBA16 = 66 MB/frame, f32 = 132 MB/frame.
2. **Source conversion for an HDR project**: HLG/PQ sources decoded to
   10-bit/f32 HLG Rec.2020 (PQ→HLG tone map); SDR sources Rec.709 →
   Rec.2020 HLG (inverse of the existing `SourceColor::decode` HLG curve:
   Rec.709 EOTF → Rec.709→Rec.2020 matrix → HLG OETF with diffuse white at
   0.2647 scene light); Apple Log → linear Rec.2020 → HLG OETF (reuse the
   ported Apple Log decode/matrices without the SDR tone compression);
   grades/LUTs applied in the HDR working space (existing SDR LUTs are not
   HDR-calibrated).
3. **Compositing**: alpha blends/transitions/effects in the float/16-bit
   space; text and solids colours interpreted in Rec.709 and converted to
   HLG on the same path.
4. **Export**: rawvideo 10-bit 4:2:0 (`yuv420p10le` / `p010le`),
   `hevc_videotoolbox` (macOS, `-profile:v main10`; no libx265, GPL) or
   other hardware HEVC encoders; pass `-color_primaries bt2020 -color_trc
   arib-std-b67 -colorspace bt2020nc` and verify with `ffprobe` that the
   colr atom / transfer is written; mp4/mov. HEVC encoder support in the
   export path is route X's work (`editroom-export`, `editroom-render/src/export.rs`
   are outside route R's files) and is a prerequisite.
5. **Preview/playback**: display HLG on SDR screens via a tone map (reuse
   the HLG→Rec.709 SDR conversion for preview only) or EDR on macOS; mark
   preview as SDR unless a real HDR display path is added.
6. **Calibration/tests**: `make-test-clip.swift hlg` clips (6 patches)
   round-tripped through HDR export hit known HLG code values; ffprobe
   tags; an SDR clip in an HDR project lands at HLG diffuse white (75 %);
   memory/performance measurement for 10-bit 4K composition.

Risks: the f32/16-bit compositor is a deep change across the render crates
(not a setting toggle); hardware HEVC Main10 encoder availability varies by
platform; without a real HDR display, validation is by code values/ffprobe
only. Until then `project.hdr = true` stays rejected rather than silently
exporting an SDR file labelled HDR.

## 5. Commands and gate self-check

Exact commands, exit codes and tails: `commands.log`. Summary:

- `git merge main --no-edit` (main `f951810`, D/A/U routes): clean merge.
- `cargo fmt --all -- --check`: exit 0.
- `cargo clippy -p editroom-render --all-targets -j 2 -- -D warnings`: exit 0.
- `cargo clippy -p editroom-editor --all-targets -j 2 -- -D warnings`: exit 0.
- `cargo clippy -p editroom-app --all-targets -j 2 -- -D warnings`: exit 0
  (incremental 4.23s; full from-scratch run earlier 2m19s under
  `/Volumes/DataExt/tmp/wave3-heavy.lock`).
- `cargo clippy -p editroom-app --all-targets --features evidence -j 2 -- -D warnings`:
  exit 0 (incremental 3.65s; full earlier 4m23s).
- `cargo test -p editroom-render --lib -j 2`: exit 0, 174 passed, 0 failed
  (2.53 s).
- `scripts/test-flake-hunt.sh --runs 100 -p editroom-render --lib`: exit 0,
  tests=174, runs=100, failed_runs=0, verdict stable (final binary, log
  `/Volumes/DataExt/tmp/wave4-render/flake_render_final2.log`).
- `scripts/api-snapshot.sh --check`: exit 0 (snapshot regenerated for
  `LogCamera`, `bake_with_camera`, `convert_rgb_with_camera`,
  `ReverseBufferConfig::preview`, `PREVIEW_REVERSE_MEMORY_BYTES`,
  `decoder_output_pix_fmt`, `MediaProvider::reverse_builds`).
- `python3 scripts/dup-ledger.py --check`: exit 0 (no unlisted duplicates,
  1 ledger row valid).
- `reverse_bench` release example: exit 0 (§1d, `reverse_bench.log`).
- `wave4_evidence` release example: exit 0 (§2, `apple_log_evidence.log`).
- `cargo test -p editroom-app --bin editroom-app -j 2 preview_worker`:
  exit 0, 7 passed, 0 failed (test build 25.26s; app has no lib target;
  includes the three preview provider tests and the two reversed-clip
  behavior tests).
- Exact command lines, timings and tails: `commands.log`.

## 6. Unverified / risks

- Reverse buffer spill discovery on Linux and Windows: pure parsers and
  candidate selection are unit-tested on macOS; not run on those OSes.
- Preview buffer reuse is tested in `editroom-app`'s `preview_worker`
  tests (including real reversed clips and the over-budget fallback); the
  editor's `render_preview_at` still disables the buffer (`Editor: Send`
  constraint). The 128 MiB preview budget is per reversed layer (1080p ≈ 15
  frames); multi-layer reversed playback adds budgets together and 2 s 1080p
  reversed clips fall back to per-frame decoding.
- HEVC decoder-output probing is cached process-wide per (path, size,
  mtime) in a 128-entry cache, so preview revisions do not spawn ffmpeg
  again for an unchanged file; a changed file is re-probed once.
- Baked source-colour cubes are cached process-wide and bounded at 40 entries
  (cleared like the original); a Log clip's exposure/temperature slider
  therefore re-bakes but does not grow memory without limit.
- Alpha-carrying layers (ProRes 4444, HEVC alpha) remain on the per-frame
  FFmpeg pipe and are not buffered.
- Apple Log: automatic detection through ffprobe 8.1 is still impossible
  (no LogTransferFunction side data); explicit document field required.
  Apple Log 2 uses a computed Wide Gamut→Rec.709 matrix (same CIE
  computation as the original; the original has no published numeric
  matrix); the Log camera is verified against formula-derived goldens, not
  against macOS/Apple's own converted frames.
- Shaping: swash 0.2.11 differences for Gurmukhi `ta+ee` and Kannada
  `ನಮಸ್ಕಾರ`/`ಕಿ` documented above; complex fonts on Linux/Windows not
  tested.
- HDR project output not implemented (feasibility only, §4).

## 7. Reuse check (写前检索)

No new dependency was added; every item extends existing code after
searching the repository first.

| item | candidate existing implementation (file:line at base main 6b4c2c2) | reuse decision |
| --- | --- | --- |
| reverse spill discovery | `crates/editroom-render/src/reverse.rs:239` `find_external_spill_dir` (macOS `/Volumes/*` only) | extended in place with platform candidates; no second discovery function |
| HEVC alpha decision | `crates/editroom-render/src/alpha.rs:84` `probe_alpha`, `:228` `decode_frame_with_probe` | reused the existing probe and first-frame decoder; did not re-implement HEVC alpha detection |
| reverse buffer provider | `crates/editroom-render/src/media.rs:144` `ensure_slot`, `:181` reversed branch | extended the existing `ReverseStore` branch to opaque HEVC; alpha stays on the existing pipe |
| preview cache | `crates/editroom-app/src/backend/preview_worker.rs:172` `CachedRender` (compositor + static notes per revision) | added the provider to the existing per-revision cache instead of a new cache; `crates/editroom-editor/src/preview.rs:79` `PreviewCache` not extended (reason: `MediaProvider` is `!Send`, `Editor` must stay `Send`) |
| reverse buffer implementation / config | `crates/editroom-render/src/reverse.rs:54` `ReverseBufferConfig`, `:280` `ReverseStore` | reused `ReverseStore`; added only a `preview()` constructor (no second buffer) and fixed its index ordering |
| Apple Log | `crates/editroom-render/src/source_color.rs` (`SourceColor::decode`/`convert_rgb`/`bake`), `compositor.rs:237` colour-map hook, `color.rs` `BakedGrade` 33³ cube | extended the existing conversion/cube/compositor hook; grep found no existing wide-gamut matrix (`wideGamut`/`appleWideGamut` absent) so one constant matrix was computed from the original primaries; reused the original `make-test-clip.swift` for the fixture |
| shaping | pinned `swash =0.2.11` + `unicode-bidi =0.3.18` in `crates/editroom-render/Cargo.toml`, `text.rs` `FontChain`/`shape_line` | extended the existing shaper pipeline; no new text crate; no CoreText binding existed in the repo so a standalone evidence-only Swift helper (`docs/evidence/p2/wave4-render/ctshape.swift`) was written rather than adding an objc dependency |
| HDR project output | `crates/editroom-editor/src/composed.rs:331`, `crates/editroom-export/src/plan.rs:195`, `crates/editroom-render/src/export.rs` encoder args | not implemented (feasibility only); no parallel HDR path added |
