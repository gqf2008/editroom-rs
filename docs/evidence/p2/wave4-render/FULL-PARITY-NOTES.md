# Wave 4 route R — suggested FULL-PARITY.md §10 updates

> Suggestions for the Leader to fold into `docs/FULL-PARITY.md` §10 when
> merging `team/render-parity4`. Not edited here by instruction.

## 倒放缓冲覆盖范围 — from "部分" to covered (with stated limits)

- Non-alpha HEVC now goes through the same `ReverseStore` prefetch buffer as
  H.264 (`crates/editroom-render/src/media.rs`, `ensure_slot`: a plain HEVC
  stream is classified by the decoder's output pixel format — `yuva420p`
  alpha plane keeps the per-frame FFmpeg pipe because `VideoDecoder` returns
  opaque BGRA; `yuv420p` uses the regular `VideoDecoder`/reverse buffer.
  Pixel values are not used; the probe is cached per path/size/mtime).
- Preview playback (app `backend/preview_worker.rs` `CachedRender`) keeps one
  `MediaProvider` across frames of a document revision and prefetches
  reversed clips into memory (`ReverseBufferConfig::preview()`, 128 MiB,
  `spill_dir: None` — preview never writes spill files); a revision change
  drops the provider/store; over-budget clips record a note and fall back to
  per-frame backward seek. The editor's per-call `Editor::render_preview_at`
  still uses `disabled()` because `MediaProvider` is not `Send` (FFmpeg
  input contexts) and `Editor` must stay `Send`; documented in
  `crates/editroom-editor/src/preview.rs`.
- Spill directory discovery is cross-platform and only ever uses
  `<mount>/tmp` (created on demand, writability probed, falls through
  unwritable candidates): macOS `/Volumes/*/tmp`; Linux `/media/*/tmp`,
  `/mnt/*/tmp`, `/run/media/*/tmp` (two-level) plus removable-media mounts
  and shared filesystems (virtiofs/9p/NFS/SMB) from `/proc/mounts`;
  internal partitions and system directories excluded; Windows non-system
  drives `X:\tmp` only. No external directory -> stays memory-only and logs
  once on stderr.
- Multi-fixture benchmark (resolution/fps/duration/HEVC) and byte-identical
  pixel checks: see `docs/evidence/p2/wave4-render/`.
- Limits: alpha-carrying layers keep the FFmpeg pipe path (no buffer);
  spill directory discovery on Linux/Windows is unit-tested pure logic only
  (not run on those OSes); memory-only preview budget fits a few full-res
  frames, longer reversed clips still fall back to per-frame seek.

## HDR / Log 源色彩管理 — Apple Log explicit conversion done; detection and HDR output still open

- Explicit `other.sourceColor = "appleLog"` / `"appleLog2"` now performs the
  real conversion ported from `Editroom/Engine/SourceColor.swift` (Apple Log
  curve, Rec.2020 / Apple Wide Gamut -> Rec.709 matrices, the Log camera
  Exposure/Temperature/Highlights-recovery step, knee 0.9 roll-off, Rec.709
  encoding; grade skips Exposure/Temperature for Log clips like the
  original `ColorGrade.cube(for:log:)`; `look_is_log` + a `.cube` look
  keeps the Log pixels and the grade's Exposure/Temperature, as the original
  `keepsLog`). Baked cubes are cached in a 40-entry bounded cache.
- Automatic detection still **not supported**: `scripts/make-test-clip.swift
  applelog` produces a clip ffprobe 8.1 reports as `color_transfer=bt709`,
  `color_primaries=bt2020`, no side data; documents must set
  `other.sourceColor` explicitly.
- HDR project output (`project.hdr = true`): not implemented; feasibility
  conclusion and minimal path in `docs/evidence/p2/wave4-render/REPORT.md`
  §4 (needs a 10-bit / float compositing path, HLG Rec.2020 working space,
  10-bit HEVC Main10 encoder with `bt2020` / `arib-std-b67` / `bt2020nc`
  tags; the current BGRA8 compositor and `export.rs` encoder args are
  8-bit Rec.709 only).

## Indic / 复杂文字 shaping — verified against CoreText for 7 scripts, with two swash limitations

- Compared `shape_line` (swash 0.2.11) glyph ids and pen positions against
  CoreText `CTLine`/`CTRun` on face 0 of the same system font files:
  Devanagari, Gujarati, Gurmukhi, Khmer, Kannada, Tamil, Myanmar all match
  on the tested words/syllables except two documented swash differences
  (Gurmukhi `ta + ee` left as two glyphs instead of precomposed 206;
  Kannada `ನಮಸ್ಕಾರ` vattu/matra order swapped vs CoreText and HarfBuzz) and
  one zero-advance blank glyph difference (Kannada `ಕಿ`).
- Fixed in `crates/editroom-render/src/text.rs`: per-character script
  resolution and script-run splitting (Common/Inherited join the surrounding
  script, instead of shaping a multi-script font segment with the first
  script); joiners/spacing marks/variation selectors/format characters now
  stay in the base character's font segment; complex-script system fonts
  are inserted before the broad-coverage fallback for the scripts present in
  the text; glyph placement now advances the pen by each glyph's own
  advance inside a cluster (multi-glyph Indic/Khmer clusters previously put
  the second glyph at the cluster's first pen — e.g. Devanagari `नमस्ते`
  vowel sign was 96.9 px too far left and Khmer coengs stacked at x=0).
- Added follow-on script font paths for Telugu, Malayalam, Bengali, Sinhala,
  Oriya, Tibetan, Thai (not CoreText-verified here). The CoreText golden
  tests are macOS-gated and resolve fonts through `script_font_candidates`,
  skipping when a font is missing (Linux/Windows stay green); complex
  scripts on Linux/Windows were not run on those OSes. Still unsupported /
  unverified: line breaking/wrapping (unchanged), cluster-level font
  fallback (emoji ZWJ sequences etc.), TTC face index other than 0.
