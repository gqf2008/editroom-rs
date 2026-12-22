//! CPU compositor and composed export for editroom-rs.
//!
//! The crate turns a [`RenderSpec`] — output size/fps/background, layers
//! (media, solid colour, text), transforms, blend modes, grades/looks/LUTs,
//! transitions, fades, freezes, speed ramps and reversed time — into BGRA8
//! frames, and can pipe those frames into an `ffmpeg` subprocess to encode
//! an mp4/mov with atomic output, progress and cancellation.
//!
//! Ported semantics follow the original Editroom Swift sources:
//! - grading, built-in looks and wheels: `Model/ColorGrade.swift`;
//! - blend modes: `Model/Project.swift` (`BlendMode`) + Photoshop formulas;
//! - transitions, fades, layer compositing order: `Engine/TimelineCompositor.swift`
//!   and `Project.transitionSpan` (`Model/Project.swift:1135–1190`);
//! - speed ramps, SourceClock, freeze/reverse: `Model/SpeedRamp.swift`;
//! - text layout/outline/shadow defaults: `TextRenderer` in
//!   `Engine/CompositionBuilder.swift:600–710` and `Model/Project.swift:59–106`.
//!
//! Module map:
//! - [`frame`]: BGRA frame, bilinear sampling, pixel diff;
//! - [`blend`]: 18 blend modes + straight-alpha compositing;
//! - [`color`]: [`GradeParams`], built-in looks, three-way wheels;
//! - [`effects`]: clip effects (`Engine/ClipEffects.swift`): green screen,
//!   mask, film grain, Hue/Saturation + Levels, drop shadow;
//! - [`lut`]: `.cube` 1D/3D parsing and trilinear sampling;
//! - [`transition`]: dissolve/wipe/dip-to-black and fade curves;
//! - [`reframe`]: fit/letterbox/fill-crop and aspect output sizes;
//! - [`source`]: [`SpeedRamp`] and [`SourceClock`] time mapping;
//! - [`source_color`]: HDR (HLG/PQ) → SDR Rec.709 source conversion and
//!   source colour detection;
//! - [`text`]: `ab_glyph` text rasterisation with outline/shadow/CJK fallback;
//! - [`spec`]: the input structures ([`RenderSpec`], [`RenderLayer`], …);
//! - [`project`]: adapter from `editroom_project::Project`;
//! - [`compositor`]: [`Compositor`] + [`FrameProvider`];
//! - [`alpha`]: ProRes 4444 / HEVC-alpha decoding and capability detection;
//! - [`media`]: [`MediaProvider`] decoding media layers from disk;
//! - [`export`]: [`export_composed`] piping frames to ffmpeg.
//!
//! Quick example (no files needed):
//!
//! ```
//! use editroom_render::{Compositor, NoFrames, RenderLayer, RenderSpec, Rgba};
//!
//! let mut spec = RenderSpec::new(64, 36, 30.0);
//! spec.layers.push(RenderLayer::solid("bg", Rgba::new(0.0, 0.0, 1.0, 1.0), 0.0, 1.0));
//! let mut compositor = Compositor::new(spec).unwrap();
//! let frame = compositor.render_frame(0.5, &mut NoFrames).unwrap();
//! assert_eq!((frame.width, frame.height), (64, 36));
//! assert!(frame.get(10, 10).b > 0.9);
//! ```

#![forbid(unsafe_code)]

pub mod alpha;
pub mod blend;
pub mod captions;
pub mod color;
pub mod compositor;
pub mod effects;
pub mod error;
pub mod export;
pub mod frame;
pub mod lut;
pub mod media;
pub mod project;
pub mod reframe;
pub mod reverse;
pub mod source;
pub mod source_color;
pub mod spec;
pub mod text;
pub mod transition;

pub use alpha::{
    AlphaProbe, DecodedAlphaFrame, HevcAlphaSupport, decode_frame_with_alpha,
    hevc_alpha_capability, probe_alpha,
};
pub use blend::{BlendMode, composite_pixel};
pub use captions::{
    CAPTION_OUTLINE_WIDTH, CaptionOverlay, caption_active_word, caption_overlay, caption_text,
    caption_text_spec, composite_captions,
};
pub use color::{GradeParams, WheelPoint, builtin_look_names, is_builtin_look, level_offset};
pub use compositor::{Compositor, FrameProvider, NoFrames};
pub use effects::supported_effects;
pub use error::{RenderError, Result};
pub use export::{
    RateControl, available_audio_encoders, available_encoders, compare_exported_frame,
    export_composed, export_composed_with, frame_time, select_audio_encoder, select_encoder_for,
};
pub use frame::{Frame, Rgba, mean_abs_diff};
pub use lut::{CubeLut, LutError, MAX_1D_SIZE, MAX_3D_SIZE};
pub use media::{MediaProvider, decode_single_frame};
pub use project::render_spec_from_project;
pub use reframe::{
    FitMode, Placement, ReframeSpec, cover_canvas, fit_placement, parse_aspect, reframe,
    reframe_centered, scale_to_fit,
};
pub use reverse::{
    DEFAULT_REVERSE_MEMORY_BYTES, MAX_REVERSE_FRAMES, PREVIEW_REVERSE_MEMORY_BYTES,
    ReverseBufferConfig, ReverseStore, find_external_spill_dir,
};
pub use source::{SourceClock, SpeedRamp};
pub use source_color::{
    LogCamera, SourceColor, probe_source_color, probe_source_colors, probe_source_colors_with,
};
pub use spec::{
    ClipEffects, Container, ExportOptions, ExportProgress, ExportReport, LayerSource,
    ReframeOutput, RenderLayer, RenderSpec, TransformSpec, TransitionInstance,
};
pub use text::{
    TextAlign, TextHighlight, TextOutline, TextShadow, TextSpec, available_font_paths,
    opaque_pixel_count, text_frame,
};
pub use transition::{
    FadeCurve, TransitionKind, TransitionSpec, WipeDirection, WipeSpec, mix_dip_to_black,
    mix_dissolve, mix_transition, mix_wipe,
};
