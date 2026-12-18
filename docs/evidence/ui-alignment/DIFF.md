# UI alignment — region by region

Reference: the original Editroom screenshot, `Editroom/docs/screenshot.webp`
(2000×1191 px; ~1.167 px/pt → a 1714×1021 pt window on a bigger display).
Our render: `editroom-app --capture --size 1714x1021`, clamped by this
machine's display to **1470×923 pt** (2940×1846 px at 2×). The whole-window
pair scales both to the same width; each region pair crops both images by
their own layout at the same logical scale. Regenerate with
`CARGO_JOBS=4 scripts/ui-align.sh` (pairs land in this directory).

Colors are `Theme.swift` `Palette.dark` hexes, which the reference also
uses; the samples below were taken from the reference PNG with a pixel
probe and compare equal unless noted.

## Summary

| Region | Status |
| --- | --- |
| Title bar | aligned (window clamp + drawn window buttons aside) |
| Media panel | aligned structurally; real thumbnails replace the reference's stock clips |
| Viewer + transport | aligned; the fit-width and stock frame differ |
| Inspector | aligned structurally; one icon glyph and the curve shape differ |
| Timeline toolbar | aligned |
| Track headers | aligned |
| Ruler | aligned at the reference's width; 2s labels at our clamped width |
| Clips | aligned structurally; filmstrip tile shape follows the source (16:9 here) |
| Playhead / markers / bottom bar | aligned / no markers in the reference / aligned |

## Title bar (`titlebar.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Height | 52 pt | 52 pt (`TITLEBAR_HEIGHT`) |
| Background | `#111111` (`panel`) + bottom hairline | same (`HAIRLINE_SOLID #1F1F1F`) |
| Window buttons | macOS traffic lights, 12 pt, 8 pt gaps, x≈18 pt | drawn 12 pt dots in the macOS colors (`#FF5F57/#FEBC2E/#28C840`) at the same spot — the native buttons need a window-server round trip that stalls a locked session (noted in code) |
| Title | "Editroom" 12.5 pt `textDim`, centered | same |
| Right | "Magic" capsule (wand + 11.5 semibold, `button #242424`) + white "Export" pill (h 28, r 14, `text #F2F2F0`, `onText` type 12 semibold) | same |
| Tab strip | none (single project) | none |

## Media panel (`media.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Width | 252 pt | 252 pt (`LIBRARY_WIDTH`) |
| Background | `#111111` + right hairline | same |
| Header | "MEDIA" 10 pt semibold, tracked 1.6, `textDim`; right: title / solid / import keys ~24 pt | same, `LineIcon` family (1.3 pt stroke, 16-grid); the "title" key is the `Text` frame glyph |
| Search | h 30, r 8, `field #181818`, 1 px `ink 8.5%`, magnifier 12 pt + "Search" 12 pt `textFaint` | same |
| Grid | 2 columns × 6 visible rows; tile 109×61 pt (16:9), r 8 | the same grid; tile 108×61, gap 8 |
| Duration badge | mono 9.5 semibold on `black 62%`, r 4, inset 5 pt, bottom-right | same |
| Name | 11.5 pt `text` under the tile | same |
| Thumbnails | stock Editroom clips | real `editroom_media::thumbnail` of the `.media/demo` files (different footage, same treatment) |
| Audio-only items | — | two extra tiles below the fold (music/voice) with no thumbnail, 0:00 badge — the demo library lists them so A2's bed is reachable |

## Viewer and transport (`viewer.png`, `transport.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Picture | decoded frame, 16:9, height-fitted with side bars on `#0A0A0A`, square corners | same (`ObjectFit::Contain` on the viewer bg); a real `dillama-arrival` frame via `VideoDecoder`/`thumbnail` |
| Padding | 16 pt top, 22 pt sides | same |
| Transport height | 76 pt | 76 pt (`TRANSPORT_HEIGHT`) |
| Timecode | `00:00:00:00` mono 20 pt medium + `/ 00:00:17:05` mono 11 pt `textFaint` | `00:00:00:00 / 00:00:17:10` (cut 17.4 s at 24 fps); Menlo instead of SF Mono (GPUI has no system-mono family name) |
| Keys | to-start, step-back, 46 pt white play + 5 pt `transport #161616` ring, step-forward, to-end; filled glyphs | same (28 pt hit boxes, 2 pt gaps) |
| Right | loop, 2-column level meter, "Fit ⌄" pill (h 24, r 12, `raised #1A1A1A`), full-screen | same; the meter draws 6/5 of 8 segments |

## Inspector (`inspector.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Width | 320 pt + left hairline | 320 pt (`INSPECTOR_WIDTH`) |
| Header | film glyph + clip name 13 semibold | same (glyph follows the clip kind: film / Text / Repeat for sound) |
| Section heads | `⌄` chevron 9 pt + tracked caps 10 pt `textDim`, ~14 pt above | same |
| Fade rows | arrow glyph 13 pt, label 11.5 pt, 1.5 pt track + 12 pt dot, mono `0.00s` box (48×22, r 6, `field`), curve dropdown (40×22) | same; AUDIO FADE In shows 0.20s with the accent curve, VIDEO rows grey |
| Curve glyph | ref: straight diagonal grey; the accent one curved red | straight `Curve` icon both; the accent curve is a straight line in accent color — **differs**: the reference's accent curve is an ease-in arc (a curved glyph lands with the curve editor) |
| GRADE wheels | 68 pt rings, hue ring ≈ 4 pt, muted saturation, faint axis cross, 8 pt white knob, labels 11.5 `textDim` | same 68 pt ring, 48-segment hue ring (GPUI 0.3.0 has no conic gradient), axis cross, 8 pt knob |
| Grade rows | 5 rows: sun/half-circle/drop/thermometer/brush glyphs, label 11.5, slider, mono value box (56×22) `+0.00`, `0`… | same; glyph shapes are our 1.3 pt line family (the reference uses SF Symbols) |
| Readout values | `+0.00`, `0`, `0`, `0`, `0` | same |

## Timeline toolbar (`toolbar.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Span | full window width, h 44 pt, `panel` bg | same |
| Left | tool tray (r 9, `bg`, 30×24 keys: cursor on, scissors), "Split", "Delete" 11.5 pt `textDim` | same |
| Right | Strip / Snap / Sticky bright (`text`), Skin dim, Audio dimmest, fit glyph (`arrow.left.and.right`) | same states and order |

## Track headers (`tracks.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Column | 176 pt + right hairline | 176 pt (`TRACK_HEADER_WIDTH`) |
| Bands | corner 26, "+ Video" 26+hairline, V2, V1, divider 9+hairline, A1, A2, "+ Audio" | same (`YLayout`: zone 26, rows 54, gap 1, divider 9) — row height 54 pt measured from the reference |
| Video headers | "V2" mono 11.5 semibold + eye 20 pt key + lock key | same (`MiniKey` 20×20 r 5, `field`) |
| Audio headers | "A1" + M + S + lock + gain pill (h 22, r 6, mono 10) + 4 pt meter | same; the meter draws 5 of 12 segments lit |

## Ruler and playhead

| Item | Reference | Ours |
| --- | --- | --- |
| Height | 26 pt, panel bg, bottom hairline | same |
| Ticks | 1 s majors with labels `0:01`…`0:17`, 4 subdivisions, mono 10 `textFaint` | at the reference's 1714 pt width: 1 s majors (`87 pt/s ≥ 86`); at our clamped 1470 pt width the lanes are 73 pt/s so the step rule picks 2 s — **differs only because of the clamped window width** |
| Playhead | accent `#FF4A1C` flag (16 pt wide, shoulders 13, tip 19) + 1 pt stem to the bottom | same (`PlayheadView` path, rounded cap) |
| Markers | none in the reference | `MarkerView` + ruler flag + lane line implemented; the demo cut has no markers |

## Clips (`tracks.png`)

| Item | Reference | Ours |
| --- | --- | --- |
| Shape | row − 6 pt, r 6, 1 pt `clipStroke #2C2C2C`; selected 1.5 pt white | same |
| Video fill | `video #1E1E1E`, filmstrip frames with 1 pt gaps, name 10.5 semibold white top-left over the picture | same; frames come from `editroom_media::filmstrip`, tile = source aspect × 48 pt (16:9 here, so ~85 pt wide); the reference's tiles are narrower because its sources are portrait-ish |
| Grade mark | small hue wheel dot after the name ("● Graded") | 9 pt wheel dot (`draw_grade_dot`) |
| Audio clips | `audio #151515`, name + gain ("−16.0 dB") top-left, mirrored waveform silhouette around the centre, amplitude follows gain | same; silhouette from `waveform()` RMS, normalised per window then scaled by `10^(dB/20)` |
| Music bed | full-width A2 clip, long fade-in and fade-out diagonals with round handles | same (`draw_fades`, 3.5 pt handles) |
| Offline clip | hatched dark block ("dance-club") | same (`hatch_block`), plus the demo's font/colour names instead of the reference's |
| Text clip | dark `textClip #1B1B1B` block "Text: Vlog Intro" | same |
| Linked selection | V1 clip and its A1 twin both outlined | same |
| A1 fade triangles | the reference shows small fade diagonals at almost every A1 clip boundary | only clips with fade handles draw them — the demo sets fades on the music bed and the last V1 clip; **differs** (data, not drawing code) |

## Bottom bar and scrollbars

| Item | Reference | Ours |
| --- | --- | --- |
| Horizontal zoom bar | 15 pt panel slot, capsule thumb with round grips | same slot + thumb capsule; grip circles are not drawn separately |
| Vertical scrollbar | 15 pt right slot | same |
| "+ Audio" row | partially visible above the bar | same |

## Known non-structural differences (kept, with reasons)

1. **Window shape**: reference 1714×1021 pt; ours clamps to 1470×923 on this display, so the viewer column is 230 pt narrower and the timeline starts 55 pt higher in the region crops.
2. **Fonts**: sans is the system UI font (SF Pro, same as the original); mono is Menlo instead of SF Mono (GPUI 0.3.0 has no system-monospace family); letter-spacing is faked with hair spaces (GPUI has no tracking); text shadows are faked with an offset dark copy.
3. **Footage**: the demo cut uses the `.media/demo` files (dillama / bbb / sintel) in a layout mirroring the reference (V2 two shorts + title, V1 fifteen clips with a gap and an offline hatch, A1 linked twins, A2 music bed), not the reference's stock clips; the clip names are the demo files' names.
4. **Music waveform**: the demo's `music.m4a` is a steady chord, so its normalised RMS reads as a filled band; the reference bed is speech/music with visible peaks.
5. **Curve dropdown glyph** for the accent curve is a straight diagonal, not the reference's ease-in arc.
6. **Icons for the inspector rows** (sun/contrast/drop/thermometer/brush) are hand-drawn 1.3 pt line glyphs in the project's icon family, not SF Symbols.
7. **Window buttons** are drawn, not native (locked-session limitation), and do not hover/click.
