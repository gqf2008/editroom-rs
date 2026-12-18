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
  status); TTC face index remains 0. What the tests verify is exactly:
  "fi" ligature, "AV" kerning, Arabic joining forms, Hebrew/mixed bidi and
  tracking. Swash also implements mark attachment and complex-script
  (Indic, …) reordering for fonts with those tables, but this crate has no
  fixture or test for them and does not claim them as verified (the module
  doc says the same).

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
  goes through the same path. The app `ExportRequest` has no crop-centre
  field, so there is no app preview crop overlay driving this yet; that is
  recorded as issue 7 in `docs/issues/README.md` (the comment in
  `export_composed.rs` says so rather than claiming overlay agreement).
- Threshold/rounding consistency (review P2-7): `editroom-export`'s
  `Reframe::crops` now uses the same 0.001 aspect tolerance as
  `cover_canvas`, and `reframe::tests::cover_canvas_agrees_with_the_export_crate`
  asserts `canvas_and_offset` and `cover_canvas` return identical
  `(canvas, offset)` tuples for the app/editor shapes (both still document
  the mirror between the two crates).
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
  (`max_memory_bytes`, default 128 MiB; optional `spill_dir`;
  `disabled()` = zero budget turns the buffer off), `find_external_spill_dir`
  (device ≠ `/` check on Unix; scans `/Volumes/*/tmp`), `ReverseStore`
  (decodes the reversed layer's source window once, forwards and
  sequentially through `editroom_media::VideoDecoder`, sorted by pts;
  memory until budget, then spills frames to a temp file in the external
  directory and reads them back with seek+read; temp file removed on drop)
  and `MediaProvider::with_reverse_config`.
- Review fixes (commit 4cf9bf8):
  - P1-1: preview paths (`editroom-editor/src/preview.rs`, app
    `preview_worker.rs`) use `ReverseBufferConfig::disabled()`, so a
    per-frame preview never builds a store or writes a spill file; a
    `MediaProvider` built with a normal config builds its store once across
    repeated `frame_at` calls (test
    `media::tests::reversed_provider_builds_the_buffer_once_and_disabled_config_never_builds`).
  - P1-2: `ReverseStore::frame_at` returns `None` when `t` is outside the
    buffered pts range by more than one frame period (estimated from the
    decoded frame spacing), instead of clamping; the provider's fallback
    decoder then returns the exact out-of-window frame. Test
    `media::tests::reversed_outside_the_window_uses_the_fallback_decoder_for_the_exact_frame`
    (4 s clip, 1.5 s tail outside the window, byte-identical to a direct
    `VideoDecoder::frame_at`).
  - P2-1: `SpillGuard` RAII removes a half-written spill file if `build`
    fails part-way; `spill_guard_removes_a_half_written_file_when_dropped_early`.
  - P2-2: `build` validates the spill directory (nearest existing ancestor)
    is on an external volume and refuses an internal-disk directory before
    creating anything (`build_refuses_a_spill_dir_on_the_internal_disk`).
  - P2-3: a zero-length window stops after the first frame instead of
    decoding to EOF (`zero_length_window_decodes_one_frame_not_the_whole_file`).
  - P2-14: the spill mechanics test injects a scratch directory through a
    thread-local test-only override (no silent `return`; the internal-disk
    refusal has its own test).
- Overflow policy: over budget with a spill dir → spill to that external dir
  only (never `std::env::temp_dir`); spill failure / missing dir / internal
  dir → stderr log plus `MediaProvider` note "reverse buffer unavailable
  (…); falling back to per-frame backward seek", then the old
  `VideoDecoder::frame_at` path. Out-of-window times (transition lead-in)
  use a lazily opened fallback decoder. Successful spill records a "reverse
  buffer spilled N of M frames (bytes) to <dir>" note; decoder errors are
  recorded.
- Wired in `editroom-editor/src/composed.rs` and
  `editroom-app/src/backend/export_composed.rs` with
  `ReverseBufferConfig::with_external_spill_dir(DEFAULT_REVERSE_MEMORY_BYTES)`;
  both preview paths (editor preview, app preview worker) use `disabled()`.
- Tests: forward-decode/backward-lookup monotonicity and pixel identity
  across the buffer; out-of-window `None`; over-budget failure text without
  spill dir; spill path inside the injected directory; spill file removed
  on drop; internal-disk refusal; zero-length window; media provider
  reversed path + fallback note.
- Benchmark (`reverse_bench.log`, 60-frame 720p fixture, decode+lookup
  only; current log): direct backward seek 470.3 ms; memory prefetch
  67.4 ms build + 27.9 ms lookups (≈4.9× end-to-end, ≈17× per-frame lookup);
  16 MiB budget with external spill 235.5 ms build + 18.5 ms lookups
  (≈1.9× end-to-end), 56 frames / 206 MB spilled, 60/60 lookups
  byte-identical to the baseline. Earlier runs on the shared machine gave
  889 / 761 ms baseline and 82–106 ms builds (README lists the range).
- Limits: frames are all held/spilled for the clip's window (no LRU
  reuse across layers; one buffer per layer id); memory keeps the first
  frames that fit and spills the rest (frames near the high source end —
  played first when reversed — are typically on disk). All HEVC streams
  (the probe treats any HEVC as possibly alpha-carrying, since the alpha
  plane is only visible after decode) and every alpha-carrying layer keep
  the old per-frame pipe/decoder path rather than the buffer (review P2-4:
  cannot verify alpha through `VideoDecoder`, so they are not buffered).
  Benchmark is one fixture size, single run; preview paths disable the
  reversed-clip prefetch buffer (direct per-frame decoding).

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
  key into `RenderLayer::source_color: Option<SourceColor>`; an unknown
  spelling is tolerated as unspecified (`None`) rather than failing the
  render (review P2-5). `probe_source_colors` fills only `None` layers, so
  an explicit value is never overwritten by probing (review P1-3; test
  `source_color::tests::probe_source_colors_fills_only_unspecified_layers`
  keeps explicit HLG / Apple Log over an SDR probe). `editroom-editor`
  composed export/preview and `editroom-app` export/preview call
  `probe_source_colors` with the located ffmpeg.
- Performance (review P1-4): `SourceColor::bake` caches the 33³ cube
  process-wide per enum value (`OnceLock<Mutex<HashMap<..>>>`; test
  `bake_is_cached_per_source_color`); the app preview worker caches its
  probe results, compositor and notes per document revision (rebuilds once
  on a revision change, not per frame; test
  `compose_reuses_the_cached_render_for_one_revision_and_rebuilds_on_a_new_one`)
  and prints notes to stderr only when the note set changes; the editor
  preview probes only when its revision cache is rebuilt and keeps the
  probe notes across frames (review P2-6: `PreviewCache::probe_notes`).
- Evidence (`evidence.log`, `ffprobe.txt`, `hdr_source_colors.png`):
  ffmpeg-tagged HLG/PQ/SDR mp4 detected as hlg/pq/standard; grey 0.5 maps
  to Rec.709 0.341 (HLG), 0.404 (PQ), 0.502 (Standard); the original
  `make-test-clip.swift` clips (hlg.mov, pq.mov) are detected HLG/PQ.
  Patch strip rows for Standard/HLG/PQ/Apple Log are in
  `hdr_source_colors.png`. The HDR path's calibration constants are the
  original's macOS-fitted numbers; the tone map is a "基础 tone-map", not
  a colour-accurate ACES/3D-LUT pipeline. The `+0.0143` lift is gated by
  `min(1, y / 0.02)` so it fades out toward black and black stays black
  (review P2-15; commented in `source_color.rs`). The evidence example
  reads the FFmpeg version from `ffmpeg -version` rather than hardcoding it
  (review P2-9).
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
