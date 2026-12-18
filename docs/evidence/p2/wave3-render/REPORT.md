# Wave 3 render (route B) — report

Branch `team/render3b` (worktree `.worktrees/render3b`, based on main
`3d2bf04`). Scope: `crates/editroom-render/**`, callers in
`crates/editroom-editor/src/{composed,preview}.rs` and
`crates/editroom-app/src/backend/{export_composed,preview_worker}.rs`,
`docs/api/PUBLIC-API.md`.

## 1. Text shaping (commit 5a870a2)

- `crates/editroom-render/src/text.rs` now lays each line out through
  `unicode-bidi` (`BidiInfo::visual_runs` → visual run order, RTL runs
  reversed) and `swash` (`ShapeContext`/`Shaper::add_str` →
  `shape_with` glyph clusters). Runs are split into same-font,
  same-script segments (font fallback unchanged: `FontChain::pick_font`
  picks the first chain face with a glyph; whitespace uses the primary
  face; combining marks stay with the base's font). `ab_glyph` still
  rasterises the shaped glyph ids (swash `GlyphId` and ab_glyph `GlyphId`
  are both the u16 face glyph index); shaper y offsets are applied upward
  from the baseline.
- Reuse conclusion: `swash` + `unicode-bidi` were already pinned in
  `crates/editroom-render/Cargo.toml` (unused) by the Leader; no new
  dependency was added. No existing shaping implementation was in the repo
  (`text.rs` was per-character `h_advance` placement); the project crate's
  text model carries strings/styles only. `ab_glyph` stays for outlines.
- Tests: "fi" ligature (one glyph, not the nominal f/i; ZWNJ blocks it into
  >1 glyphs), "AV" kerning narrower than nominal advances, Arabic
  "مرحبا" gives 5 joined glyphs in reversed visual order
  (4,3,2,1,0) whose ids differ from nominal isolated forms, Hebrew pure RTL
  order (2,1,0) and mixed "abc אבג" order (0,1,2,3,6,5,4), tracking widens
  shaped "AB", and the existing Latin/CJK/outline/shadow/bold regressions.
- Evidence: `text_shaping.png` (Latin fi, Arabic, mixed Hebrew/Latin,
  CJK+Latin rows), `evidence.log` text_shaping lines.
- Limits: no line breaking/wrapping (existing layout has none); font
  fallback is per character (not per cluster with swash's `CharCluster`
  status); TTC face index remains 0; complex scripts beyond joining/marks
  have no dedicated tests (Indic reordering is enabled by swash but not
  verified here).

## 2. Cover-canvas reframe (commit ab77d19)

- Original `CompositionBuilder.build` reframe branch composes on a canvas
  that keeps the project aspect ratio and covers the output, then crops the
  output window at the reframe offset. Ported as
  `reframe::cover_canvas(src_w, src_h, out_w, out_h, cx, cy) -> (cw, ch, ox, oy)`
  (same rounding as Swift `.rounded()`; same-aspect canvas = output size,
  offset 0).
- `RenderSpec::reframe: Option<ReframeOutput>`; `Compositor::new` lays
  layers out on the cover canvas and `render_frame` crops with
  `Frame::crop` (integer window). Text sizing follows the canvas (original
  behaviour). `validate_render_spec` validates the reframe centre, output
  size and cover canvas against the 16384 px / 64 MP bounds.
- `export_composed` passes `options.reframe` (or the spec's own) into the
  compositor and no longer resamples a post-compose frame;
  `reframe_centered` uses the same cover-canvas geometry so preview crops
  agree. `project.rs` keeps `RenderSpec::reframe` `None` from the adapter.
- App caller: `editroom-app/backend/export_composed.rs` now sets
  `spec.reframe = {width: out_w, height: out_h, centre 0.5, 0.5}` instead of
  swapping the canvas to the output size and setting `FitMode::Fill`.
  `editroom-editor`'s composed export already passes `ReframeOutput` and now
  goes through the same path.
- Evidence (`evidence.log`, `reframe_vertical.*`, `ffprobe.txt`):
  1920×1080 → 1080×1920 gives cover canvas 3413×1920 offset (1167,0);
  320×180 → 180×320 cover canvas 320×568 offset x=70; exported mp4 is
  180×320 (ffprobe), 4 frames; export vs direct composition 1.256/255,
  cover-canvas export vs `reframe_centered` of the preview frame
  0.353/255. Unit tests cover the original's 3413/1167 and 1080×1920/420
  examples, anchors, clamping and validation.
- Limit: the app export sheet has no crop-centre control (`ExportRequest`
  carries none), so the app path uses the centre (0.5, 0.5); the editor
  composed export carries the centre from `ExportSettings.reframe`.

## 3. Reversed-clip prefetch buffer (commit 3839f94)

- New `crates/editroom-render/src/reverse.rs`: `ReverseBufferConfig`
  (`max_memory_bytes`, default 128 MiB; optional `spill_dir`),
  `find_external_spill_dir` (device ≠ `/` check on Unix; scans
  `/Volumes/*/tmp`), `ReverseStore` (decodes the reversed layer's source
  window once, forwards and sequentially through `editroom_media::VideoDecoder`,
  sorted by pts; memory until budget, then spills frames to a temp file in
  the external directory and reads them back with seek+read; temp file
  removed on drop) and `MediaProvider::with_reverse_config`.
- Overflow policy: over budget with a spill dir → spill to that external dir
  only (never `std::env::temp_dir`); spill failure / missing dir → stderr
  log plus `MediaProvider` note "reverse buffer unavailable (…); falling
  back to per-frame backward seek", then the old `VideoDecoder::frame_at`
  path. Out-of-window times (transition lead-in) use a lazily opened
  fallback decoder. Successful spill records a "reverse buffer spilled N of
  M frames (bytes) to <dir>" note; decoder errors are recorded.
- Wired in `editroom-editor/src/composed.rs` and
  `editroom-app/src/backend/{export_composed,preview_worker}.rs` with
  `ReverseBufferConfig::with_external_spill_dir(DEFAULT_REVERSE_MEMORY_BYTES)`.
- Tests: forward-decode/backward-lookup monotonicity and pixel identity
  across the buffer, over-budget failure text without spill dir, spill
  path inside the configured directory, spill file removed on drop, media
  provider reversed path + fallback note.
- Benchmark (`reverse_bench.log`, 60-frame 720p fixture, decode+lookup
  only): direct backward seek 761.4 ms; memory prefetch 106.0 ms build +
  47.9 ms lookups; 16 MiB budget with external spill 411.1 ms build +
  25.6 ms lookups, 56 frames / 206 MB spilled, 60/60 lookups byte-identical
  to the baseline. An earlier run gave 888.6 / 82.3+34.6 / 288.2+29.3 ms
  (shared machine).
- Limits: frames are all held/spilled for the clip's window (no LRU
  reuse across layers; one buffer per layer id); memory keeps the first
  frames that fit and spills the rest (frames near the high source end —
  played first when reversed — are typically on disk); alpha-carrying
  (ffmpeg pipe) layers still go through the old path; benchmark is one
  fixture size, single run.

## 4. HEVC alpha usable path (commit 3e0e3a4)

- Finding: the previous fixture passed `-pix_fmt yuv420p` to
  `hevc_videotoolbox`, which drops alpha at encode time, so the test only
  exercised an opaque stream. Keeping the alpha plane (`-pix_fmt ayuv`)
  makes FFmpeg 8.1's native `hevc` decoder report `yuva420p` and output the
  real alpha: a 50%-red clip decodes with centre alpha 0.498, composites
  over blue to (0.498, 0.000, 0.502, 1.0), and exports through
  `export_composed` with the blend preserved (test
  `hevc_alpha_overlay_composites_and_exports_with_the_alpha_kept`, evidence
  `hevc_alpha_decoded.png`, `hevc_alpha_over_blue.png`, `evidence.log`).
- `hevc_alpha_capability` now returns `Unknown` (not `Unsupported`) for a
  plain `hevc` decoder: `-decoders` has no alpha column and 8.1 does decode
  alpha streams; decoded alpha samples decide (`alpha_used`). Opaque
  streams still record the opaque fallback note.
- ProRes 4444 (`prores_ks -profile:v 4`, `yuva444p10le`) verified alongside
  as the fallback (centre alpha 0.502, over-blue 0.502,0,0.498,1.0):
  `hevc_alpha_ayuv.mov`, `hevc_alpha_yuv420p.mov`, `prores_4444_alpha.mov`
  in `ffprobe.txt`.
- Limits: verified on this macOS/FFmpeg 8.1 only (hevc_videotoolbox encode
  path); the alpha still rides through the per-frame ffmpeg subprocess pipe
  (unchanged from P2); HEVC alpha on Linux/Windows decoders was not tested.

## 5. HDR / Log source colour management

- New `crates/editroom-render/src/source_color.rs`: `SourceColor`
  (`Standard`, `Hlg`, `Pq`, `AppleLog`, `AppleLog2`), metadata detection
  (`from_metadata`: `arib-std-b67`/`itu-r-2100-hlg` → HLG, `smpte2084` →
  PQ, Apple Log side-data tags → Log), `probe_source_color` (ffprobe
  `color_transfer`/`color_primaries`/`side_data_list`) and
  `probe_source_colors` (fills a `RenderSpec`, returns notes).
- Conversion ported from the original `SourceColor.convert`/`decode`/
  `rollOff`/`rec709` constants: inverse HLG (diffuse white at 0.2647) and
  ST 2084 (203 nits white) curves, the Rec.2020→Rec.709 linear matrix
  (computed from the CIE primaries like the original), the macOS-fitted
  HDR compression (0.317·light^0.88 + 0.0143, knee 0.85, saturation 0.88),
  soft highlight roll-off and Rec.709 encoding. Baked into a 33³
  `BakedGrade` cube per media layer (`RenderLayer::source_color`,
  default `Standard`); `Compositor` applies it before green screen / mask /
  transform / grade (the pre-existing `PixelOps.colour` hook), including
  the effects path (the colour pass now runs once, in step 1).
- Wired: `render_spec_from_project` reads an optional `other.sourceColor`
  key (unknown spelling → `InvalidSpec`); `editroom-editor` composed
  export/preview and `editroom-app` export/preview call
  `probe_source_colors` with the located ffmpeg.
- Evidence (`evidence.log`, `ffprobe.txt`, `hdr_source_colors.png`):
  ffmpeg-tagged HLG/PQ/SDR mp4 detected as hlg/pq/standard; grey 0.5 maps
  to Rec.709 0.341 (HLG), 0.404 (PQ), 0.502 (Standard); the original
  `make-test-clip.swift` clips (hlg.mov, pq.mov) are detected HLG/PQ.
  Patch strip rows for Standard/HLG/PQ/Apple Log are in
  `hdr_source_colors.png`. The HDR path's calibration constants are the
  original's macOS-fitted numbers; the tone map is a "基础 tone-map", not
  a colour-accurate ACES/3D-LUT pipeline.
- **Apple Log is not supported (explicit)**: `make-test-clip applelog`
  produces a clip that ffprobe 8.1 reports as `color_transfer=bt709`,
  `color_primaries=bt2020`, no side data (the QuickTime
  `LogTransferFunction` tag is not exposed), so the probe detects it as
  `standard`; even when a source is explicitly marked `appleLog`/`appleLog2`
  the compositor records the `unsupported_reason` note and passes pixels
  through unchanged. Reason: no reliable tag in this pipeline and no
  verified reference conversion on this machine to validate the log curve
  against, so we do not guess. The original's Apple Log curve exists in
  `SourceColor.swift`; porting it is future work once a trusted reference
  (e.g. Apple's own converted SDR frames) is available.
- Limits: no project-level HDR output (project.hdr is still rejected by
  the editor composed export as before); no 10-bit compositing; HLG/PQ
  detection depends on container colour tags written at encode time
  (untagged files pass through as SDR).

## 6. Unverified / risks

- Text: no real-world complex-script corpus (Indic/Thai) tested; font
  fallback is character-level; shaping tests depend on the gate machine's
  system fonts (they fail loudly if no font with the needed glyphs/ligature
  exists rather than skipping).
- Reframe: app export sheet has no crop-centre input (centre 0.5 used).
- Reverse buffer: single fixture benchmark, shared machine; spill dir
  discovery is macOS-oriented (`/Volumes/*/tmp`); fallback still O(keyframe
  distance) per frame.
- HEVC alpha: macOS/FFmpeg 8.1 only; the capability enum now has `Unknown`
  (API snapshot updated).
- HDR: HLG/PQ tone map is the original's macOS-fitted approximation;
  Apple Log unsupported as stated; no HDR project export.
