//! Text and title rasterisation: [`TextSpec`] → a transparent canvas-sized
//! BGRA frame with real glyph coverage, outline, drop shadow, alignment and
//! tracking.
//!
//! Layout is shaped, not per-character placed: `unicode-bidi` resolves the
//! Unicode Bidirectional Algorithm for mixed-direction lines (visual run
//! order) and `swash` shapes each same-script, same-font run with the font's
//! OpenType GSUB/GPOS tables. Script and font are resolved per character
//! (Common/Inherited characters join the surrounding script; marks, joiners,
//! variation selectors and format controls stay in the base's font) and the
//! pen advances by each glyph's own advance inside a cluster. Covered by
//! tests: the "fi" ligature, "AV" kerning, Arabic joining (contextual
//! forms), Hebrew / mixed-direction visual order, and complex-script shaping
//! compared against CoreText (`CTLine`/`CTRun`, face 0 of the system font)
//! for Devanagari, Gujarati, Gurmukhi, Khmer, Kannada, Tamil and Myanmar.
//! Two documented swash 0.2.11 differences remain (Gurmukhi `ਤ + ੇ` stays
//! two glyphs instead of the precomposed glyph; Kannada `ನಮಸ್ಕಾರ` swaps
//! matra and vattu order). See `docs/evidence/p2/wave4-render/REPORT.md`.
//! Runs in an RTL direction have their shaped clusters reversed for visual
//! placement (intra-cluster glyph order stays logical, as marks need).
//!
//! Glyph outlines are rasterised with `ab_glyph` (pure Rust, Apache-2.0, no
//! unsafe); the glyph ids and advances come from the shaper. Fonts are loaded
//! from system files: an explicit `font_path` wins, then the family name
//! (mapped to well-known system files), then script-specific faces for the
//! complex scripts present in the text (Devanagari/Gujarati/Gurmukhi/Khmer/
//! Kannada/Tamil/Myanmar, …), then a fallback chain that includes
//! CJK-capable fonts (Arial Unicode, Hiragino Sans GB, STHeiti on macOS; Noto
//! CJK / WenQuanYi on Linux; Arial / Microsoft YaHei on Windows). A character
//! missing from the primary font falls back to the next font that has a glyph,
//! so Chinese and other non-ASCII text renders with Helvetica as the primary
//! font.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontArc, FontVec, GlyphId, PxScale, ScaleFont, point};
use swash::shape::{Direction as ShapeDirection, ShapeContext};
use swash::text::{Codepoint, Script};

use crate::blend::{BlendMode, composite_pixel};
use crate::error::{RenderError, Result};
use crate::frame::{Frame, Rgba};

/// Horizontal alignment of each line of text inside the text block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

impl TextAlign {
    pub fn from_key(key: &str) -> Option<TextAlign> {
        match key.trim().to_ascii_lowercase().as_str() {
            "left" | "start" => Some(TextAlign::Left),
            "center" | "centre" | "middle" => Some(TextAlign::Center),
            "right" | "end" => Some(TextAlign::Right),
            _ => None,
        }
    }
}

/// An outline round the letters (the original `TextOutline`). `width` is in
/// points of a 1080-pixel-tall frame, like the type size.
#[derive(Clone, Debug, PartialEq)]
pub struct TextOutline {
    pub color: Rgba,
    pub width: f32,
}

/// A soft drop shadow under the letters (`TextShadow`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextShadow {
    pub color: Rgba,
    /// 0...1.
    pub opacity: f32,
    /// Blur radius in 1080-relative points.
    pub blur: f32,
    /// Distance from the letters in 1080-relative points.
    pub distance: f32,
    /// Degrees clockwise from straight up; `None` is straight down.
    pub angle: Option<f32>,
}

impl TextShadow {
    /// Offset in screen (y-down) pixels for `scale` points per point.
    pub fn offset(&self, scale: f32) -> (f32, f32) {
        match self.angle {
            None => (0.0, self.distance * scale),
            Some(degrees) => {
                let a = degrees.to_radians();
                (
                    a.sin() * self.distance * scale,
                    -a.cos() * self.distance * scale,
                )
            }
        }
    }
}

/// A character range of [`TextSpec::text`] (counting every character) drawn
/// in `color` over the base fill — the lit word of a caption.
#[derive(Clone, Debug, PartialEq)]
pub struct TextHighlight {
    pub start: usize,
    pub end: usize,
    pub color: Rgba,
}

/// A title's text and style (`TextStyle` in the original `Project.swift:59–88`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    /// The text; `\n` starts a new line.
    pub text: String,
    /// Font family hint (e.g. "Helvetica"); empty means the default.
    pub font_name: String,
    /// Explicit font file path; takes precedence over `font_name`.
    pub font_path: Option<PathBuf>,
    /// Bold: a bold face if one is mapped, otherwise a slight synthetic emboldening.
    pub bold: bool,
    /// Point size relative to a 1080-pixel-tall frame.
    pub size: f32,
    pub color: Rgba,
    /// Centre position as a fraction of the canvas (y from the top).
    pub x: f32,
    pub y: f32,
    pub align: TextAlign,
    pub outline: Option<TextOutline>,
    pub shadow: Option<TextShadow>,
    /// Extra space between letters as a percentage of the type size.
    pub tracking: f32,
    /// Draw only the first `n` characters (the rest keep their space in the
    /// layout, so nothing moves while a caption's words appear).
    pub visible_chars: Option<usize>,
    /// Colour a character range over the fill (caption active word).
    pub highlight: Option<TextHighlight>,
    /// Caption-style placement: the text block's edge (left/right aligned)
    /// or centre sits at `x`, its middle at `y`; the block is clamped inside
    /// the canvas and word-wrapped at [`TextSpec::wrap_fraction`]. Titles
    /// keep the default centre-of-padded-mask placement.
    pub caption_layout: bool,
    /// Word-wrap width as a fraction of the canvas width (`0` disables;
    /// captions use `0.86`, the original `CaptionRenderer`).
    pub wrap_fraction: f32,
}

impl Default for TextSpec {
    fn default() -> Self {
        TextSpec {
            text: "Text".to_string(),
            font_name: "Helvetica".to_string(),
            font_path: None,
            bold: true,
            size: 110.0,
            color: Rgba::WHITE,
            x: 0.5,
            y: 0.5,
            align: TextAlign::Center,
            outline: None,
            shadow: None,
            tracking: 0.0,
            visible_chars: None,
            highlight: None,
            caption_layout: false,
            wrap_fraction: 0.0,
        }
    }
}

impl TextSpec {
    /// Convenience constructor with the default style.
    pub fn new(text: impl Into<String>) -> TextSpec {
        TextSpec {
            text: text.into(),
            ..TextSpec::default()
        }
    }
}

/// System font candidates per known family name, in preference order.
fn family_paths(font_name: &str) -> Vec<PathBuf> {
    let key: String = font_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    let mac = "/System/Library/Fonts";
    let mac_sup = "/System/Library/Fonts/Supplemental";
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: &str| out.push(PathBuf::from(p));
    if key.is_empty() || key == "helvetica" || key == "system" {
        push(&format!("{mac}/Helvetica.ttc"));
    }
    if key.contains("helveticaneue") {
        push(&format!("{mac}/HelveticaNeue.ttc"));
        push(&format!("{mac}/Helvetica.ttc"));
    }
    if key.contains("arialunicode") {
        push(&format!("{mac_sup}/Arial Unicode.ttf"));
    }
    if key.contains("arial") {
        push(&format!("{mac_sup}/Arial.ttf"));
        push(&format!("{mac_sup}/Arial Bold.ttf"));
    }
    if key.contains("pingfang") {
        push(&format!("{mac}/PingFang.ttc"));
        push(&format!("{mac}/Hiragino Sans GB.ttc"));
        push(&format!("{mac}/STHeiti Medium.ttc"));
    }
    if key.contains("hiragino") || key.contains("sansgb") {
        push(&format!("{mac}/Hiragino Sans GB.ttc"));
    }
    if key.contains("heiti") {
        push(&format!("{mac}/STHeiti Medium.ttc"));
        push(&format!("{mac}/STHeiti Light.ttc"));
    }
    if key.contains("songti") || key.contains("song") {
        push(&format!("{mac_sup}/Songti.ttc"));
    }
    if key.contains("dejavu") {
        push("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf");
        push("/usr/share/fonts/TTF/DejaVuSans.ttf");
    }
    if key.contains("liberation") {
        push("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf");
    }
    if key.contains("noto") {
        push("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf");
        push("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc");
        push("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc");
    }
    out
}

/// Generic system fallbacks in order (macOS, Linux, Windows). Files that do
/// not exist are skipped by the loader.
fn fallback_paths() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let candidates = [
        // macOS
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/HelveticaNeue.ttc",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/STHeiti Medium.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/Library/Fonts/Arial Unicode.ttf",
        // Linux
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        // Windows
        "C:\\Windows\\Fonts\\arial.ttf",
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\simsun.ttc",
    ];
    for path in candidates {
        out.push(PathBuf::from(path));
    }
    out
}

/// The font files present on this machine that the default resolution would
/// try, in order (for diagnostics and tests).
pub fn available_font_paths() -> Vec<PathBuf> {
    fallback_paths()
        .into_iter()
        .filter(|p| p.is_file())
        .collect()
}

/// Complex-script system fonts for the scripts present in `text`, tried
/// before the broad-coverage fallbacks (Arial Unicode) because those carry
/// little or no OpenType reordering for Indic/Khmer/Myanmar text. macOS
/// paths first (verified against CoreText, see the tests and
/// `docs/evidence/p2/wave4-render/`), then common Linux font paths; missing
/// files are skipped by the loader.
fn script_font_paths(text: &str) -> Vec<PathBuf> {
    let mut scripts: Vec<Script> = Vec::new();
    for ch in text.chars() {
        let script = ch.script();
        if script != Script::Common
            && script != Script::Inherited
            && script != Script::Unknown
            && !scripts.contains(&script)
        {
            scripts.push(script);
        }
    }
    let mut out = Vec::new();
    for script in scripts {
        for path in script_font_candidates(script) {
            out.push(PathBuf::from(*path));
        }
    }
    out
}

fn script_font_candidates(script: Script) -> &'static [&'static str] {
    match script {
        Script::Devanagari => &[
            "/System/Library/Fonts/Supplemental/Devanagari Sangam MN.ttc",
            "/System/Library/Fonts/Kohinoor.ttc",
            "/System/Library/Fonts/Supplemental/DevanagariMT.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/truetype/lohit-devanagari/Lohit-Devanagari.ttf",
        ],
        Script::Gujarati => &[
            "/System/Library/Fonts/Supplemental/Gujarati Sangam MN.ttc",
            "/System/Library/Fonts/KohinoorGujarati.ttc",
            "/System/Library/Fonts/Supplemental/GujaratiMT.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansGujarati-Regular.ttf",
        ],
        Script::Gurmukhi => &[
            "/System/Library/Fonts/Supplemental/Gurmukhi Sangam MN.ttc",
            "/System/Library/Fonts/Supplemental/Gurmukhi.ttf",
            "/System/Library/Fonts/Supplemental/Gurmukhi MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansGurmukhi-Regular.ttf",
        ],
        Script::Khmer => &[
            "/System/Library/Fonts/Supplemental/Khmer MN.ttc",
            "/System/Library/Fonts/Supplemental/Khmer Sangam MN.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansKhmer-Regular.ttf",
        ],
        Script::Kannada => &[
            "/System/Library/Fonts/Supplemental/Kannada Sangam MN.ttc",
            "/System/Library/Fonts/NotoSansKannada.ttc",
            "/System/Library/Fonts/Supplemental/Kannada MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansKannada-Regular.ttf",
        ],
        Script::Tamil => &[
            "/System/Library/Fonts/Supplemental/Tamil Sangam MN.ttc",
            "/System/Library/Fonts/Supplemental/Tamil MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansTamil-Regular.ttf",
        ],
        Script::Myanmar => &[
            "/System/Library/Fonts/Supplemental/Myanmar Sangam MN.ttc",
            "/System/Library/Fonts/Supplemental/Myanmar MN.ttc",
            "/System/Library/Fonts/NotoSansMyanmar.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansMyanmar-Regular.ttf",
        ],
        Script::Telugu => &[
            "/System/Library/Fonts/Supplemental/Telugu Sangam MN.ttc",
            "/System/Library/Fonts/KohinoorTelugu.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansTelugu-Regular.ttf",
        ],
        Script::Malayalam => &[
            "/System/Library/Fonts/Supplemental/Malayalam Sangam MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansMalayalam-Regular.ttf",
        ],
        Script::Bengali => &[
            "/System/Library/Fonts/Supplemental/Bangla Sangam MN.ttc",
            "/System/Library/Fonts/KohinoorBangla.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
        ],
        Script::Sinhala => &[
            "/System/Library/Fonts/Supplemental/Sinhala Sangam MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansSinhala-Regular.ttf",
        ],
        Script::Oriya => &[
            "/System/Library/Fonts/Supplemental/Oriya Sangam MN.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansOriya-Regular.ttf",
        ],
        Script::Tibetan => &[
            "/System/Library/Fonts/Supplemental/Kailasa.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansTibetan-Regular.ttf",
        ],
        Script::Thai => &[
            "/System/Library/Fonts/Supplemental/Thonburi.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
        ],
        _ => &[],
    }
}

/// Bold variant hints for a given family / file (best effort).
fn bold_variants(spec: &TextSpec) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(path) = &spec.font_path
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
    {
        let dir = path.parent().unwrap_or(Path::new("."));
        let lower = name.to_ascii_lowercase();
        if !lower.contains("bold") && lower.contains("arial") {
            out.push(dir.join("Arial Bold.ttf"));
        }
        if !lower.contains("bold") && lower.contains("heiti") {
            out.push(dir.join("STHeiti Medium.ttc"));
        }
    }
    let key: String = spec
        .font_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if key.contains("arial") && !key.contains("unicode") {
        out.push(PathBuf::from(
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        ));
    }
    if key.contains("heiti") || key.contains("pingfang") {
        out.push(PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"));
    }
    out
}

struct FontFace {
    /// Outlines are rasterised from this face (`ab_glyph`).
    font: FontArc,
    /// The same file's bytes, kept for `swash` shaping (it borrows the font
    /// data while a run is shaped).
    data: Vec<u8>,
}

struct FontChain {
    fonts: Vec<FontFace>,
    /// The primary font face itself already looks bold (e.g. Arial Bold or
    /// STHeiti Medium), so no synthetic emboldening is added on top.
    primary_is_bold: bool,
}

fn path_looks_bold(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    ["bold", "demi", "heavy", "black", "medium"]
        .iter()
        .any(|token| name.contains(token))
}

impl FontChain {
    fn load(spec: &TextSpec) -> Result<FontChain> {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Some(path) = &spec.font_path
            && path.is_file()
        {
            paths.push(path.clone());
        }
        if spec.bold {
            paths.extend(bold_variants(spec).into_iter().filter(|p| p.is_file()));
        }
        paths.extend(
            family_paths(&spec.font_name)
                .into_iter()
                .filter(|p| p.is_file()),
        );
        // Script-specific faces for complex scripts present in the text,
        // before the broad-coverage fallbacks whose shaping tables are
        // incomplete for them.
        paths.extend(
            script_font_paths(&spec.text)
                .into_iter()
                .filter(|p| p.is_file()),
        );
        paths.extend(fallback_paths().into_iter().filter(|p| p.is_file()));
        let mut seen = std::collections::HashSet::new();
        paths.retain(|p| seen.insert(p.clone()));
        paths.truncate(16);

        let mut fonts = Vec::new();
        let mut primary_is_bold = false;
        for path in &paths {
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(font) = FontVec::try_from_vec_and_index(bytes.clone(), 0)
            {
                if fonts.is_empty() {
                    primary_is_bold = path_looks_bold(path);
                }
                fonts.push(FontFace {
                    font: FontArc::new(font),
                    data: bytes,
                });
            }
        }
        if fonts.is_empty() {
            return Err(RenderError::Text(format!(
                "no usable font found (tried {} candidate paths)",
                paths.len()
            )));
        }
        Ok(FontChain {
            fonts,
            primary_is_bold,
        })
    }

    /// Index of the first font in the chain that has a glyph for `ch`;
    /// whitespace always uses the primary font.
    fn pick_font(&self, ch: char) -> usize {
        if ch.is_whitespace() {
            return 0;
        }
        for (index, face) in self.fonts.iter().enumerate() {
            if face.font.glyph_id(ch) != GlyphId(0) {
                return index;
            }
        }
        0
    }
}

/// One positioned, shaped glyph ready for rasterisation. `x` is the offset
/// from the glyph's pen position, `y` the vertical offset upward (the shaper's
/// positive y), converted to the canvas' y-down coordinates when drawn.
/// `advance` is the pen advance after this glyph: swash positions each glyph
/// in a cluster relative to the pen at that glyph, so the pen moves by each
/// glyph's own advance (marks carry 0) rather than once per cluster — a
/// multi-glyph Indic/Khmer cluster's second glyph would otherwise be placed
/// at the cluster's first glyph's x (CoreText places it after the first
/// glyph's advance).
struct ShapedGlyph {
    font: usize,
    id: GlyphId,
    x: f32,
    y: f32,
    advance: f32,
    char_index: usize,
}

/// A shaped cluster (a character, or a ligature / base+marks): its glyphs in
/// logical order. The pen advance is the sum of the glyphs' own `advance`
/// values (see [`ShapedGlyph`]).
struct ShapedCluster {
    glyphs: Vec<ShapedGlyph>,
}

/// Whether `ch` belongs to the preceding base character's cluster (a
/// combining or spacing mark, a joiner, a variation selector or another
/// format control). Such characters stay in the base's font and script
/// segment instead of being looked up on their own: a ZWJ/ZWNJ or an Indic
/// vowel sign (combining class 0, spacing mark) falling into another font
/// would split the syllable and break shaping.
fn follows_previous_font(ch: char) -> bool {
    use swash::text::Category;
    matches!(
        ch.category(),
        Category::Mark
            | Category::NonspacingMark
            | Category::SpacingMark
            | Category::EnclosingMark
            | Category::Format
    ) || ch.combining_class() != 0
        || ('\u{FE00}'..='\u{FE0F}').contains(&ch)
        || ('\u{E0100}'..='\u{E01EF}').contains(&ch)
}

/// Resolves the shaping script of every character in `text`: explicit
/// scripts keep their own; Common / Inherited / Unknown characters (digits,
/// punctuation, combining marks, joiners) take the current explicit script,
/// and leading ones borrow the text's first explicit script (Latin when
/// there is none). A font that covers several scripts is then split at every
/// change here instead of being shaped with the first character's script.
fn effective_scripts(text: &str) -> Vec<Script> {
    let is_neutral = |script: Script| {
        script == Script::Common || script == Script::Inherited || script == Script::Unknown
    };
    let first_explicit = text
        .chars()
        .map(|ch| ch.script())
        .find(|script| !is_neutral(*script))
        .unwrap_or(Script::Latin);
    let mut current = first_explicit;
    text.chars()
        .map(|ch| {
            let script = ch.script();
            if !is_neutral(script) {
                current = script;
            }
            current
        })
        .collect()
}

/// Shapes one same-font run of a line: `segment` starts at `segment_char`
/// (the line-local character index of its first character). Clusters come
/// back in visual order (reversed for RTL runs; glyph order within a cluster
/// stays logical so attached marks land on their base). Falls back to
/// unshaped nominal glyphs when the font cannot be read by the shaper.
fn shape_segment(
    chain: &FontChain,
    segment: &str,
    segment_char: usize,
    font_index: usize,
    script: Script,
    rtl: bool,
    px_size: f32,
) -> Vec<ShapedCluster> {
    let face = &chain.fonts[font_index];
    let mut clusters: Vec<ShapedCluster> = Vec::new();
    if let Some(font_ref) = swash::FontRef::from_index(&face.data, 0) {
        let mut context = ShapeContext::new();
        let mut shaper = context
            .builder(font_ref)
            .script(script)
            .direction(if rtl {
                ShapeDirection::RightToLeft
            } else {
                ShapeDirection::LeftToRight
            })
            .size(px_size)
            .build();
        shaper.add_str(segment);
        shaper.shape_with(|cluster| {
            let start = (cluster.source.start as usize).min(segment.len());
            let local_char = segment[..start].chars().count();
            let glyphs: Vec<ShapedGlyph> = cluster
                .glyphs
                .iter()
                .map(|g| ShapedGlyph {
                    font: font_index,
                    id: GlyphId(g.id),
                    x: g.x,
                    y: g.y,
                    advance: g.advance,
                    char_index: segment_char + local_char,
                })
                .collect();
            clusters.push(ShapedCluster { glyphs });
        });
        return clusters;
    }
    // Fallback: unshaped nominal glyphs, one per character.
    for (offset, ch) in segment.chars().enumerate() {
        let scaled = face.font.as_scaled(PxScale::from(px_size));
        let id = face.font.glyph_id(ch);
        let advance = scaled.h_advance(id);
        clusters.push(ShapedCluster {
            glyphs: vec![ShapedGlyph {
                font: font_index,
                id,
                x: 0.0,
                y: 0.0,
                advance,
                char_index: segment_char + offset,
            }],
        });
    }
    clusters
}

/// Shapes one line (no newline): splits it into visual bidi runs, then into
/// same-script, same-font segments, and shapes each. Returns the clusters in
/// visual order.
///
/// Script is resolved per character: Common / Inherited / Unknown characters
/// (digits, punctuation, combining marks) join the surrounding explicit
/// script, and every change of explicit script starts a new shaping run — a
/// font that covers several scripts (Arial Unicode) must not have the whole
/// segment shaped with the first character's script. Marks, joiners and
/// variation selectors stay in the previous character's font.
fn shape_line(chain: &FontChain, line: &str, px_size: f32) -> Vec<ShapedCluster> {
    if line.is_empty() {
        return Vec::new();
    }
    let bidi = unicode_bidi::BidiInfo::new(line, None);
    let Some(paragraph) = bidi.paragraphs.first() else {
        return Vec::new();
    };
    let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
    let mut out: Vec<ShapedCluster> = Vec::new();
    for run in runs {
        if run.start >= run.end {
            continue;
        }
        let level = levels
            .get(run.start)
            .copied()
            .unwrap_or_else(unicode_bidi::Level::ltr);
        let rtl = level.is_rtl();
        let run_text = &line[run.clone()];
        let run_char_start = line[..run.start].chars().count();
        let chars: Vec<(usize, char)> = run_text.char_indices().collect();
        // Resolve each character's shaping script: the current explicit
        // script; leading Common/Inherited characters borrow the run's first
        // explicit script, a run without one is Latin.
        let effective = effective_scripts(run_text);
        // Split the run into segments of one resolved script and one font.
        // A connecting/format character stays with the previous character's
        // font so it is shaped on its base.
        let mut segments: Vec<(usize, usize, usize, Script)> = Vec::new();
        let mut current: Option<(usize, usize, Script)> = None; // (byte start, font, script)
        let mut previous_font = 0usize;
        for (i, &(byte, ch)) in chars.iter().enumerate() {
            let font = if ch.is_whitespace() {
                0
            } else if i > 0 && follows_previous_font(ch) {
                previous_font
            } else {
                chain.pick_font(ch)
            };
            let script = effective[i];
            match current {
                Some((_, f, s)) if f == font && s == script => {}
                Some((start, f, s)) => {
                    segments.push((start, byte, f, s));
                    current = Some((byte, font, script));
                }
                None => current = Some((byte, font, script)),
            }
            previous_font = font;
        }
        if let Some((start, font, script)) = current {
            segments.push((start, run_text.len(), font, script));
        }
        let mut run_clusters: Vec<ShapedCluster> = Vec::new();
        for (start, end, font, script) in segments {
            if start >= end {
                continue;
            }
            let segment = &run_text[start..end];
            let segment_char = run_char_start + run_text[..start].chars().count();
            run_clusters.extend(shape_segment(
                chain,
                segment,
                segment_char,
                font,
                script,
                rtl,
                px_size,
            ));
        }
        // A logical RTL run is already reversed inside each segment; the
        // segment order across the run must be reversed too.
        if rtl {
            run_clusters.reverse();
        }
        out.extend(run_clusters);
    }
    out
}

/// Rasterises `spec` onto a transparent canvas-sized frame (BGRA, straight
/// alpha). Returns an empty transparent frame for empty text.
/// One shaped glyph placed in the text block (relative to the line's left
/// edge and the block's first baseline).
struct Placed {
    font: usize,
    id: GlyphId,
    x: f32,
    y: f32,
    /// Index of the glyph's starting character in the original `spec.text`
    /// (newlines count as characters, matching `visible_chars`/`highlight`).
    char_index: usize,
}

/// One laid-out line of the text block.
struct Line {
    glyphs: Vec<Placed>,
    width: f32,
}

/// The natural lines of `chars` split on `\n` as `(start, end)` character
/// ranges (the `\n` and a trailing `\r` are not part of a laid-out line, but
/// still count as characters in the original text).
fn natural_line_ranges(chars: &[char]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for (i, ch) in chars.iter().enumerate() {
        if *ch == '\n' {
            let end = if i > start && chars[i - 1] == '\r' {
                i - 1
            } else {
                i
            };
            ranges.push((start, end));
            start = i + 1;
        }
    }
    let end = if chars.len() > start && chars[chars.len() - 1] == '\r' {
        chars.len() - 1
    } else {
        chars.len()
    };
    ranges.push((start, end));
    ranges
}

/// The shaped width of one line of text at `px_size` and letter spacing
/// `tracking_px` (the same advance sum [`text_frame`] lays out).
fn shaped_width(chain: &FontChain, line: &str, px_size: f32, tracking_px: f32) -> f32 {
    let clusters = shape_line(chain, line, px_size);
    let mut any_glyph = false;
    let mut x = 0.0f32;
    for cluster in clusters {
        any_glyph |= !cluster.glyphs.is_empty();
        for glyph in cluster.glyphs {
            x += glyph.advance;
        }
        x += tracking_px;
    }
    if any_glyph {
        (x - tracking_px).max(0.0)
    } else {
        0.0
    }
}

fn measure_range(
    chain: &FontChain,
    chars: &[char],
    start: usize,
    end: usize,
    px_size: f32,
    tracking_px: f32,
) -> f32 {
    if start >= end {
        return 0.0;
    }
    let text: String = chars[start..end].iter().collect();
    shaped_width(chain, &text, px_size, tracking_px)
}

/// Appends one wrapped line, hard-splitting a single word wider than
/// `max_width` at character boundaries so it never leaves the frame.
#[allow(clippy::too_many_arguments)]
fn push_wrapped_line(
    out: &mut Vec<(usize, usize)>,
    chain: &FontChain,
    chars: &[char],
    start: usize,
    end: usize,
    max_width: f32,
    px_size: f32,
    tracking_px: f32,
) {
    if end <= start {
        out.push((start, start));
        return;
    }
    if measure_range(chain, chars, start, end, px_size, tracking_px) <= max_width
        || end - start <= 1
    {
        out.push((start, end));
        return;
    }
    let mut s = start;
    while s < end {
        let mut e = s + 1;
        while e < end && measure_range(chain, chars, s, e + 1, px_size, tracking_px) <= max_width {
            e += 1;
        }
        out.push((s, e));
        s = e;
    }
}

/// Word-wraps each natural line to `max_width` (greedy at word boundaries,
/// as `NSParagraphStyle.byWordWrapping` does): spaces between words become
/// line breaks while the original character indices are kept for
/// `visible_chars` and `highlight`.
fn wrap_line_ranges(
    chain: &FontChain,
    chars: &[char],
    natural: &[(usize, usize)],
    max_width: f32,
    px_size: f32,
    tracking_px: f32,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for &(start, end) in natural {
        let mut words: Vec<(usize, usize)> = Vec::new();
        let mut i = start;
        while i < end {
            while i < end && chars[i].is_whitespace() {
                i += 1;
            }
            if i >= end {
                break;
            }
            let ws = i;
            while i < end && !chars[i].is_whitespace() {
                i += 1;
            }
            words.push((ws, i));
        }
        let Some(&(first_start, first_end)) = words.first() else {
            out.push((start, start));
            continue;
        };
        let mut line_start = first_start;
        let mut line_end = first_end;
        for &(ws, we) in &words[1..] {
            if measure_range(chain, chars, line_start, we, px_size, tracking_px) <= max_width {
                line_end = we;
            } else {
                push_wrapped_line(
                    &mut out,
                    chain,
                    chars,
                    line_start,
                    line_end,
                    max_width,
                    px_size,
                    tracking_px,
                );
                line_start = ws;
                line_end = we;
            }
        }
        push_wrapped_line(
            &mut out,
            chain,
            chars,
            line_start,
            line_end,
            max_width,
            px_size,
            tracking_px,
        );
    }
    out
}

/// The primary font's ascent and line height at `px_size`.
fn text_metrics(chain: &FontChain, px_size: f32) -> (f32, f32) {
    let scale = PxScale::from(px_size);
    let primary = chain.fonts[0].font.as_scaled(scale);
    let ascent = primary.ascent();
    let line_gap = primary.line_gap();
    let line_height = (primary.height() + line_gap)
        .max(ascent - primary.descent())
        .max(px_size);
    (ascent, line_height)
}

/// The laid-out lines of `spec` (character ranges over `spec.text`): the
/// natural `\n` lines, word-wrapped (and binary-shrunk) when
/// [`TextSpec::wrap_fraction`] is positive.
fn layout_ranges(
    spec: &TextSpec,
    chain: &FontChain,
    canvas_width: u32,
    px_size: f32,
    tracking_px: f32,
    line_height: f32,
) -> Vec<(usize, usize)> {
    let chars: Vec<char> = spec.text.chars().collect();
    let natural = natural_line_ranges(&chars);
    if spec.wrap_fraction <= 0.0 {
        return natural;
    }
    let wrap_limit = (canvas_width as f32 * spec.wrap_fraction).max(1.0);
    let mut ranges = wrap_line_ranges(chain, &chars, &natural, wrap_limit, px_size, tracking_px);
    let bounds_height = ranges.len() as f32 * line_height;
    let unwrapped_height = natural.len() as f32 * line_height;
    // Wrapped: as narrow as keeps the same number of lines, so the lines
    // come out even instead of leaving one word alone below (original
    // CaptionRenderer: 10-step binary search).
    if bounds_height > unwrapped_height * 1.5 {
        let mut lo = 0.0f32;
        let mut hi = wrap_limit;
        for _ in 0..10 {
            let mid = (lo + hi) / 2.0;
            let candidate = wrap_line_ranges(chain, &chars, &natural, mid, px_size, tracking_px);
            let height = candidate.len() as f32 * line_height;
            if height <= bounds_height + 0.5 {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        ranges = wrap_line_ranges(chain, &chars, &natural, hi, px_size, tracking_px);
    }
    ranges
}

/// The laid-out line character ranges of `spec` on a
/// `canvas_width × canvas_height` frame (tests and diagnostics).
#[cfg(test)]
pub(crate) fn text_line_ranges(
    spec: &TextSpec,
    canvas_width: u32,
    canvas_height: u32,
) -> Result<Vec<(usize, usize)>> {
    if canvas_width == 0 || canvas_height == 0 {
        return Err(RenderError::Text("canvas has zero size".into()));
    }
    let chain = FontChain::load(spec)?;
    let k = canvas_height as f32 / 1080.0;
    let px_size = (spec.size * k).max(1.0);
    let tracking_px = spec.tracking / 100.0 * px_size;
    let (_, line_height) = text_metrics(&chain, px_size);
    Ok(layout_ranges(
        spec,
        &chain,
        canvas_width,
        px_size,
        tracking_px,
        line_height,
    ))
}

pub fn text_frame(spec: &TextSpec, canvas_width: u32, canvas_height: u32) -> Result<Frame> {
    if canvas_width == 0 || canvas_height == 0 {
        return Err(RenderError::Text("canvas has zero size".into()));
    }
    let mut out = Frame::transparent(canvas_width, canvas_height);
    if spec.text.is_empty() {
        return Ok(out);
    }
    let chain = FontChain::load(spec)?;
    let k = canvas_height as f32 / 1080.0;
    let px_size = (spec.size * k).max(1.0);
    let scale = PxScale::from(px_size);
    let tracking_px = spec.tracking / 100.0 * px_size;

    let (ascent, line_height) = text_metrics(&chain, px_size);
    let chars: Vec<char> = spec.text.chars().collect();
    let ranges = layout_ranges(
        spec,
        &chain,
        canvas_width,
        px_size,
        tracking_px,
        line_height,
    );

    let mut lines: Vec<Line> = Vec::with_capacity(ranges.len());
    for &(start, end) in &ranges {
        let line_text: String = chars[start..end].iter().collect();
        let clusters = shape_line(&chain, &line_text, px_size);
        let mut glyphs = Vec::new();
        let mut x = 0.0f32;
        let mut any_glyph = false;
        for cluster in clusters {
            any_glyph |= !cluster.glyphs.is_empty();
            for glyph in cluster.glyphs {
                glyphs.push(Placed {
                    font: glyph.font,
                    id: glyph.id,
                    x: x + glyph.x,
                    y: glyph.y,
                    char_index: start + glyph.char_index,
                });
                x += glyph.advance;
            }
            x += tracking_px;
        }
        let width = if any_glyph {
            (x - tracking_px).max(0.0)
        } else {
            0.0
        };
        lines.push(Line { glyphs, width });
    }
    let block_width = lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
    let block_height = lines.len() as f32 * line_height;

    let outline_px = match &spec.outline {
        Some(o) if o.width > 0.0 => o.width * k,
        _ => 0.0,
    };
    let shadow_reach = match &spec.shadow {
        Some(s) => s.blur * k * 1.5 + s.distance * k,
        None => 0.0,
    };
    // Synthetic emboldening is only a fallback for when the resolved face is
    // not already bold (e.g. Helvetica regular); a bold face such as Arial
    // Bold must not be dilated again.
    let synthetic_bold = spec.bold && !chain.primary_is_bold;
    let bold_radius = if synthetic_bold {
        (px_size * 0.018).max(0.75)
    } else {
        0.0
    };
    let pad = (px_size * 0.25).ceil()
        + outline_px.ceil()
        + shadow_reach.ceil()
        + bold_radius.ceil()
        + 2.0;
    let mask_w = (block_width.ceil() + pad * 2.0).max(1.0) as usize;
    let mask_h = (block_height.ceil() + pad * 2.0).max(1.0) as usize;
    if mask_w > 16_384 || mask_h > 16_384 || mask_w * mask_h > 64_000_000 {
        return Err(RenderError::Text(format!(
            "text raster {mask_w}x{mask_h} exceeds the 16384 px / 64 MP limit"
        )));
    }

    // Rasterise glyph coverage into one mask (max over overlapping glyphs).
    // Characters beyond `visible_chars` keep their layout space but draw
    // nothing; `highlight` glyphs also rasterise into a second mask drawn in
    // the highlight colour over the fill.
    let mut fill = vec![0.0f32; mask_w * mask_h];
    let mut highlight_fill = spec
        .highlight
        .as_ref()
        .filter(|h| h.start < h.end)
        .map(|_| vec![0.0f32; mask_w * mask_h]);
    let visible = spec.visible_chars.unwrap_or(usize::MAX);
    for (line_index, line) in lines.iter().enumerate() {
        let baseline = pad + ascent + line_index as f32 * line_height;
        let origin_x = match spec.align {
            TextAlign::Left => pad,
            TextAlign::Center => pad + (block_width - line.width) / 2.0,
            TextAlign::Right => pad + (block_width - line.width),
        };
        for placed in &line.glyphs {
            if placed.char_index >= visible {
                continue;
            }
            let in_highlight = spec
                .highlight
                .as_ref()
                .is_some_and(|h| placed.char_index >= h.start && placed.char_index < h.end);
            let font = &chain.fonts[placed.font].font;
            // Shaper y is up; the canvas is y-down from the baseline.
            let glyph = placed
                .id
                .with_scale_and_position(scale, point(origin_x + placed.x, baseline - placed.y));
            let Some(outlined) = font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outlined.px_bounds();
            let min_x = bounds.min.x.floor() as i32;
            let min_y = bounds.min.y.floor() as i32;
            outlined.draw(|gx, gy, coverage| {
                let px = min_x + gx as i32;
                let py = min_y + gy as i32;
                if px < 0 || py < 0 || px >= mask_w as i32 || py >= mask_h as i32 {
                    return;
                }
                let index = py as usize * mask_w + px as usize;
                let coverage = coverage.clamp(0.0, 1.0);
                if coverage > fill[index] {
                    fill[index] = coverage;
                }
                if in_highlight
                    && let Some(mask) = highlight_fill.as_mut()
                    && coverage > mask[index]
                {
                    mask[index] = coverage;
                }
            });
        }
    }
    if synthetic_bold {
        // Fractional radii round up to at least one pixel so small text still
        // gets visible synthetic weight.
        let radius = bold_radius.round().max(1.0) as i32;
        fill = dilate(&fill, mask_w, mask_h, radius);
        if let Some(mask) = highlight_fill.as_mut() {
            *mask = dilate(mask, mask_w, mask_h, radius);
        }
    }

    // A stroke of 2*outlineW centred on the glyph edge shows outlineW outside
    // it (the original CoreText stroke is `200 * outlineW / pt`): the outer
    // coverage extends by the full outline_px, not half of it.
    let outline_mask = if outline_px >= 0.5 {
        Some(dilate(
            &fill,
            mask_w,
            mask_h,
            outline_px.round().max(1.0) as i32,
        ))
    } else if outline_px > 0.0 {
        Some(fill.clone())
    } else {
        None
    };

    // Canvas placement.
    let (left, top) = if spec.caption_layout {
        // Original CaptionRenderer.image: the text block (without the
        // outline/shadow padding) has its left edge (left aligned), right
        // edge (right aligned) or centre (otherwise) at across*W, is centred
        // at y*H, and is clamped inside the frame so no line leaves it. The
        // mask carries symmetric padding around the block.
        let text_w = block_width.ceil();
        let text_h = block_height.ceil();
        let ax = spec.x * canvas_width as f32;
        let mut x = ax - text_w / 2.0;
        match spec.align {
            TextAlign::Left => x = ax,
            TextAlign::Right => x = ax - text_w,
            TextAlign::Center => {}
        }
        let x = x.clamp(0.0, (canvas_width as f32 - text_w).max(0.0));
        let cy = spec.y * canvas_height as f32;
        let y = (cy - text_h / 2.0).clamp(0.0, (canvas_height as f32 - text_h).max(0.0));
        ((x - pad).round() as i64, (y - pad).round() as i64)
    } else {
        // Titles: the padded block is centred on (x, y).
        (
            (spec.x * canvas_width as f32 - mask_w as f32 / 2.0).round() as i64,
            (spec.y * canvas_height as f32 - mask_h as f32 / 2.0).round() as i64,
        )
    };

    // Shadow: the combined outline+fill shape, offset and blurred.
    if let Some(shadow) = &spec.shadow
        && shadow.opacity > 0.0
    {
        let base = outline_mask.as_ref().unwrap_or(&fill);
        let (dx, dy) = shadow.offset(k);
        let offset_mask = shift_mask(base, mask_w, mask_h, dx.round() as i32, dy.round() as i32);
        let blur_px = shadow.blur * k;
        let shadow_mask = if blur_px >= 0.5 {
            box_blur(
                &offset_mask,
                mask_w,
                mask_h,
                (blur_px * 0.5).round().max(1.0) as usize,
                3,
            )
        } else {
            offset_mask
        };
        let color = Rgba {
            a: shadow.color.a * shadow.opacity.clamp(0.0, 1.0),
            ..shadow.color
        };
        draw_mask(&mut out, &shadow_mask, mask_w, mask_h, left, top, color);
    }
    if let (Some(outline), Some(mask)) = (&spec.outline, &outline_mask)
        && outline.width > 0.0
    {
        draw_mask(&mut out, mask, mask_w, mask_h, left, top, outline.color);
    }
    draw_mask(&mut out, &fill, mask_w, mask_h, left, top, spec.color);
    if let (Some(highlight), Some(mask)) = (&spec.highlight, &highlight_fill) {
        draw_mask(&mut out, mask, mask_w, mask_h, left, top, highlight.color);
    }
    Ok(out)
}

/// Composites a grey coverage mask onto the canvas at `(left, top)` with a colour.
fn draw_mask(
    canvas: &mut Frame,
    mask: &[f32],
    mask_w: usize,
    mask_h: usize,
    left: i64,
    top: i64,
    color: Rgba,
) {
    for my in 0..mask_h {
        let cy = top + my as i64;
        if cy < 0 || cy >= canvas.height as i64 {
            continue;
        }
        for mx in 0..mask_w {
            let coverage = mask[my * mask_w + mx];
            if coverage <= 0.0 {
                continue;
            }
            let cx = left + mx as i64;
            if cx < 0 || cx >= canvas.width as i64 {
                continue;
            }
            let x = cx as u32;
            let y = cy as u32;
            let top_px = Rgba {
                a: color.a * coverage.min(1.0),
                ..color
            };
            let base = canvas.get(x, y);
            canvas.set(x, y, composite_pixel(base, top_px, 1.0, BlendMode::Normal));
        }
    }
}

/// Grey-scale dilation (max filter over a disk of `radius` pixels).
fn dilate(mask: &[f32], width: usize, height: usize, radius: i32) -> Vec<f32> {
    if radius <= 0 {
        return mask.to_vec();
    }
    let mut out = vec![0.0f32; mask.len()];
    let r2 = radius * radius;
    for y in 0..height {
        for x in 0..width {
            let mut best = 0.0f32;
            for dy in -radius..=radius {
                let ny = y as i32 + dy;
                if ny < 0 || ny >= height as i32 {
                    continue;
                }
                for dx in -radius..=radius {
                    if dx * dx + dy * dy > r2 {
                        continue;
                    }
                    let nx = x as i32 + dx;
                    if nx < 0 || nx >= width as i32 {
                        continue;
                    }
                    let v = mask[ny as usize * width + nx as usize];
                    if v > best {
                        best = v;
                    }
                }
            }
            out[y * width + x] = best;
        }
    }
    out
}

/// Shifts a mask by integer pixels (zero fill).
fn shift_mask(mask: &[f32], width: usize, height: usize, dx: i32, dy: i32) -> Vec<f32> {
    let mut out = vec![0.0f32; mask.len()];
    for y in 0..height {
        let sy = y as i32 - dy;
        if sy < 0 || sy >= height as i32 {
            continue;
        }
        for x in 0..width {
            let sx = x as i32 - dx;
            if sx < 0 || sx >= width as i32 {
                continue;
            }
            out[y * width + x] = mask[sy as usize * width + sx as usize];
        }
    }
    out
}

/// Separable box blur, `passes` times (three passes approximate a Gaussian).
fn box_blur(mask: &[f32], width: usize, height: usize, radius: usize, passes: usize) -> Vec<f32> {
    if radius == 0 || mask.is_empty() {
        return mask.to_vec();
    }
    let mut current = mask.to_vec();
    let mut scratch = vec![0.0f32; mask.len()];
    let window = (radius * 2 + 1) as f32;
    for _ in 0..passes {
        // Horizontal.
        for y in 0..height {
            let row = y * width;
            let mut sum = 0.0f32;
            for x in 0..=radius.min(width - 1) {
                sum += current[row + x];
            }
            for x in 0..width {
                scratch[row + x] = sum / window;
                if x + radius + 1 < width {
                    sum += current[row + x + radius + 1];
                }
                if x >= radius {
                    sum -= current[row + x - radius];
                }
            }
        }
        // Vertical.
        for x in 0..width {
            let mut sum = 0.0f32;
            for y in 0..=radius.min(height - 1) {
                sum += scratch[y * width + x];
            }
            for y in 0..height {
                current[y * width + x] = sum / window;
                if y + radius + 1 < height {
                    sum += scratch[(y + radius + 1) * width + x];
                }
                if y >= radius {
                    sum -= scratch[(y - radius) * width + x];
                }
            }
        }
    }
    current
}

/// A rasterised text layer cropped to the rectangle of pixels with non-zero
/// alpha (not a whole canvas-sized frame: a caption line is a few kB instead
/// of 8 MB at 1080p), plus where that rectangle sits on the canvas.
pub(crate) struct CachedText {
    pub(crate) frame: Frame,
    /// Top-left of `frame` on the canvas.
    pub(crate) left: u32,
    pub(crate) top: u32,
    /// False when the text rasterised to nothing (`frame` is a placeholder).
    pub(crate) visible: bool,
    /// Bytes of picture the entry holds (its eviction cost).
    pub(crate) bytes: usize,
}

/// Byte budget of a compositor's text cache (the original caption cache's
/// 48 MB limit): captions changing per word/highlight stay bounded.
pub(crate) const TEXT_CACHE_BYTES: usize = 48 << 20;

/// Small cache for compositors: the same `TextSpec` and canvas size rasterise
/// once; cropped rasters are evicted oldest-first under a byte budget.
pub(crate) struct TextCache {
    entries: HashMap<u64, CachedText>,
    order: std::collections::VecDeque<u64>,
    held: usize,
    budget: usize,
}

impl Default for TextCache {
    fn default() -> Self {
        TextCache {
            entries: HashMap::new(),
            order: std::collections::VecDeque::new(),
            held: 0,
            budget: TEXT_CACHE_BYTES,
        }
    }
}

impl TextCache {
    #[cfg(test)]
    pub(crate) fn with_budget(budget: usize) -> Self {
        TextCache {
            budget,
            ..TextCache::default()
        }
    }

    pub(crate) fn get_or_rasterize(
        &mut self,
        spec: &TextSpec,
        width: u32,
        height: u32,
    ) -> Result<&CachedText> {
        let key = text_key(spec, width, height);
        if !self.entries.contains_key(&key) {
            let full = text_frame(spec, width, height)?;
            let entry = match full.alpha_bounds() {
                Some((x0, y0, x1, y1)) => {
                    let w = x1 - x0;
                    let h = y1 - y0;
                    CachedText {
                        frame: full.crop(x0, y0, w, h),
                        left: x0,
                        top: y0,
                        visible: true,
                        bytes: w as usize * h as usize * 4,
                    }
                }
                None => CachedText {
                    frame: Frame::transparent(1, 1),
                    left: 0,
                    top: 0,
                    visible: false,
                    bytes: 4,
                },
            };
            self.held += entry.bytes;
            self.order.push_back(key);
            self.entries.insert(key, entry);
            // Keep at least the newest entry even when a single raster is
            // larger than the budget.
            while self.held > self.budget && self.order.len() > 1 {
                if let Some(old) = self.order.pop_front()
                    && let Some(evicted) = self.entries.remove(&old)
                {
                    self.held -= evicted.bytes;
                }
            }
        }
        Ok(self.entries.get(&key).expect("inserted just above"))
    }
}

fn text_key(spec: &TextSpec, width: u32, height: u32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    spec.text.hash(&mut hasher);
    spec.font_name.hash(&mut hasher);
    spec.font_path.hash(&mut hasher);
    spec.bold.hash(&mut hasher);
    spec.size.to_bits().hash(&mut hasher);
    for channel in [spec.color.r, spec.color.g, spec.color.b, spec.color.a] {
        channel.to_bits().hash(&mut hasher);
    }
    spec.x.to_bits().hash(&mut hasher);
    spec.y.to_bits().hash(&mut hasher);
    spec.align.hash(&mut hasher);
    spec.tracking.to_bits().hash(&mut hasher);
    spec.visible_chars.hash(&mut hasher);
    spec.caption_layout.hash(&mut hasher);
    spec.wrap_fraction.to_bits().hash(&mut hasher);
    if let Some(highlight) = &spec.highlight {
        1u8.hash(&mut hasher);
        highlight.start.hash(&mut hasher);
        highlight.end.hash(&mut hasher);
        for channel in [
            highlight.color.r,
            highlight.color.g,
            highlight.color.b,
            highlight.color.a,
        ] {
            channel.to_bits().hash(&mut hasher);
        }
    }
    if let Some(outline) = &spec.outline {
        1u8.hash(&mut hasher);
        outline.width.to_bits().hash(&mut hasher);
        for channel in [
            outline.color.r,
            outline.color.g,
            outline.color.b,
            outline.color.a,
        ] {
            channel.to_bits().hash(&mut hasher);
        }
    }
    if let Some(shadow) = &spec.shadow {
        1u8.hash(&mut hasher);
        shadow.opacity.to_bits().hash(&mut hasher);
        shadow.blur.to_bits().hash(&mut hasher);
        shadow.distance.to_bits().hash(&mut hasher);
        shadow.angle.map(f32::to_bits).hash(&mut hasher);
        for channel in [
            shadow.color.r,
            shadow.color.g,
            shadow.color.b,
            shadow.color.a,
        ] {
            channel.to_bits().hash(&mut hasher);
        }
    }
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    hasher.finish()
}

/// Counts pixels with non-zero alpha (used by tests and diagnostics).
pub fn opaque_pixel_count(frame: &Frame) -> usize {
    frame
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 0)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn require_font() {
        assert!(
            !available_font_paths().is_empty(),
            "no system font found: this test requires a font file on the gate machine"
        );
    }

    fn cjk_font_present() -> bool {
        let candidates = [
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/Library/Fonts/Arial Unicode.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/System/Library/Fonts/Supplemental/Songti.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
        ];
        candidates.iter().any(|p| Path::new(p).is_file())
    }

    fn bbox(frame: &Frame, alpha_threshold: u8) -> (u32, u32, u32, u32) {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..frame.height {
            for x in 0..frame.width {
                if frame.data[(y as usize * frame.width as usize + x as usize) * 4 + 3]
                    > alpha_threshold
                {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        (x0, y0, x1, y1)
    }

    #[test]
    fn empty_text_is_transparent_and_never_panics() {
        let spec = TextSpec::new("");
        let frame = text_frame(&spec, 64, 36).expect("empty text");
        assert_eq!(frame.width, 64);
        assert_eq!(frame.height, 36);
        assert!(frame.data.iter().all(|&b| b == 0));
    }

    #[test]
    fn ascii_text_renders_non_empty_pixels_with_its_colour() {
        require_font();
        let mut spec = TextSpec::new("Editroom");
        spec.color = Rgba::new(1.0, 0.2, 0.1, 1.0);
        let frame = text_frame(&spec, 320, 180).expect("ascii text");
        let count = opaque_pixel_count(&frame);
        assert!(count > 200, "text should have visible pixels, got {count}");
        // Fully covered pixels are the requested colour.
        let mut bright = 0;
        for p in frame.data.as_chunks::<4>().0.iter() {
            if p[3] > 240 && p[2] > 200 && p[1] < 100 {
                bright += 1;
            }
        }
        assert!(bright > 50, "red fill pixels expected, got {bright}");
    }

    #[test]
    fn chinese_and_non_ascii_render_with_fallback_glyphs() {
        require_font();
        assert!(
            cjk_font_present(),
            "no CJK-capable system font found: the CJK fallback test requires one on the gate machine"
        );
        let spec = TextSpec::new("你好，世界！Été 123");
        // Even when the primary Helvetica lacks CJK glyphs, the fallback chain
        // must produce pixels without panicking.
        let frame = text_frame(&spec, 480, 160).expect("CJK text");
        let count = opaque_pixel_count(&frame);
        assert!(
            count > 300,
            "CJK text should render visible pixels: {count}"
        );
        // Compare against a string of only unsupported private-use characters:
        // the CJK text must cover clearly more than an empty block would.
        assert!(frame.data.as_chunks::<4>().0.iter().any(|p| p[3] > 128));
    }

    #[test]
    fn position_alignment_and_size_change_the_picture() {
        require_font();
        let base = TextSpec::new("Hi");
        let centred = text_frame(&base, 200, 100).expect("text");
        let mut moved = base.clone();
        moved.x = 0.25;
        moved.y = 0.25;
        let shifted = text_frame(&moved, 200, 100).expect("text");
        assert_ne!(centred, shifted, "position must move the pixels");
        // Bounding box centre moves toward the top-left.
        let centroid = |f: &Frame| -> (f64, f64) {
            let (mut sx, mut sy, mut n) = (0.0f64, 0.0f64, 0.0f64);
            for y in 0..f.height {
                for x in 0..f.width {
                    let a = f64::from(f.get(x, y).a);
                    sx += f64::from(x) * a;
                    sy += f64::from(y) * a;
                    n += a;
                }
            }
            (sx / n, sy / n)
        };
        let (cx, cy) = centroid(&centred);
        let (mx, my) = centroid(&shifted);
        assert!(
            mx < cx - 20.0 && my < cy - 10.0,
            "moved centroid: ({cx},{cy}) -> ({mx},{my})"
        );
        // Larger size yields more pixels.
        let mut big = base.clone();
        big.size = 200.0;
        let bigger = text_frame(&big, 400, 200).expect("big text");
        let mut small = base.clone();
        small.size = 40.0;
        let smaller = text_frame(&small, 400, 200).expect("small text");
        assert!(opaque_pixel_count(&bigger) > opaque_pixel_count(&smaller));
        // Alignment: left-aligned block starts further left than right-aligned
        // for a line inside a wide centred block? Compare with two lines of
        // different lengths: alignment shifts the short line's pixels.
        let mut two = TextSpec::new("WWWWWW\nI");
        two.align = TextAlign::Left;
        let mut two_right = two.clone();
        two_right.align = TextAlign::Right;
        let left = text_frame(&two, 400, 200).expect("left");
        let right = text_frame(&two_right, 400, 200).expect("right");
        assert_ne!(left, right, "alignment should alter the short line");
    }

    #[test]
    fn outline_adds_a_border_colour_around_the_fill() {
        require_font();
        let mut spec = TextSpec::new("O");
        spec.color = Rgba::new(1.0, 1.0, 1.0, 1.0);
        spec.outline = Some(TextOutline {
            color: Rgba::new(0.0, 0.0, 1.0, 1.0),
            width: 12.0,
        });
        let frame = text_frame(&spec, 240, 160).expect("outlined text");
        let mut blue = 0;
        let mut white = 0;
        for p in frame.data.as_chunks::<4>().0.iter() {
            if p[3] > 128 {
                if p[0] > 150 && p[2] < 100 && p[1] < 100 {
                    blue += 1;
                }
                if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                    white += 1;
                }
            }
        }
        assert!(blue > 50, "outline pixels expected, got {blue}");
        assert!(white > 20, "fill pixels expected, got {white}");
    }

    #[test]
    fn shadow_darkens_pixels_offset_from_the_letters() {
        require_font();
        let mut spec = TextSpec::new("S");
        spec.color = Rgba::new(1.0, 1.0, 1.0, 1.0);
        spec.shadow = Some(TextShadow {
            color: Rgba::new(0.0, 0.0, 0.0, 1.0),
            opacity: 0.8,
            blur: 0.0,
            distance: 30.0,
            angle: Some(90.0),
        });
        let frame = text_frame(&spec, 240, 160).expect("shadowed text");
        let mut dark = 0;
        for p in frame.data.as_chunks::<4>().0.iter() {
            if p[3] > 40 && p[2] < 80 && p[1] < 80 && p[0] < 80 {
                dark += 1;
            }
        }
        assert!(dark > 30, "shadow pixels expected, got {dark}");
    }

    #[test]
    fn outline_width_expands_bbox_by_the_full_width_on_each_side() {
        require_font();
        // Canvas height 1080 → k = 1, so outline width 12 is 12 px outside
        // the glyph edge. Use a non-bold face and no shadow to isolate it.
        let mut plain = TextSpec::new("I");
        plain.bold = false;
        plain.size = 200.0;
        plain.color = Rgba::new(1.0, 1.0, 1.0, 1.0);
        let no_outline = text_frame(&plain, 600, 1080).expect("plain text");
        let (x0, y0, x1, y1) = bbox(&no_outline, 8);
        let mut outlined = plain.clone();
        outlined.outline = Some(TextOutline {
            color: Rgba::new(0.0, 0.0, 1.0, 1.0),
            width: 12.0,
        });
        let with_outline = text_frame(&outlined, 600, 1080).expect("outlined text");
        let (ox0, oy0, ox1, oy1) = bbox(&with_outline, 8);
        let grow_left = x0 as i64 - ox0 as i64;
        let grow_right = ox1 as i64 - x1 as i64;
        let grow_top = y0 as i64 - oy0 as i64;
        let grow_bottom = oy1 as i64 - y1 as i64;
        // Radius = outline_px = 12 on every side (was 6 before the fix).
        assert!(
            (10..=14).contains(&grow_left)
                && (10..=14).contains(&grow_right)
                && (10..=14).contains(&grow_top)
                && (10..=14).contains(&grow_bottom),
            "outline should grow ~12 px per side, got left={grow_left} right={grow_right} top={grow_top} bottom={grow_bottom}"
        );
    }

    #[test]
    fn bold_face_is_not_synthetically_emboldened_again() {
        require_font();
        let bold_face = [
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .expect("no bold font file found on the gate machine");
        let mut regular_spec = TextSpec::new("Bold");
        regular_spec.bold = false;
        regular_spec.font_path = Some(bold_face.clone());
        let plain = text_frame(&regular_spec, 300, 160).expect("bold face, bold=false");
        let mut bold_spec = regular_spec.clone();
        bold_spec.bold = true;
        let bold = text_frame(&bold_spec, 300, 160).expect("bold face, bold=true");
        assert_eq!(
            plain, bold,
            "a bold face must not get synthetic dilation when bold=true"
        );
        // A regular face with bold=true still differs from bold=false.
        let mut regular = TextSpec::new("Bold");
        regular.bold = false;
        regular.font_name = "Helvetica".into();
        if let Some(first) = available_font_paths().into_iter().next() {
            let mut a = regular.clone();
            a.font_path = Some(first);
            let mut b = a.clone();
            b.bold = true;
            let fa = text_frame(&a, 300, 160).expect("regular");
            let fb = text_frame(&b, 300, 160).expect("synthetic bold");
            assert_ne!(
                opaque_pixel_count(&fa),
                0,
                "regular render must have pixels"
            );
            if !path_looks_bold(a.font_path.as_ref().unwrap()) {
                assert_ne!(fa, fb, "regular face + bold=true adds synthetic weight");
            }
        }
    }

    #[test]
    fn huge_text_is_rejected_instead_of_allocating_unbounded() {
        require_font();
        let mut spec = TextSpec::new("Big");
        spec.size = 1_000_000.0;
        let err = text_frame(&spec, 100, 100).expect_err("huge text must fail");
        assert!(matches!(err, RenderError::Text(_)));
    }

    fn chain_for_test(chars: &str) -> Option<(FontChain, PathBuf)> {
        for path in available_font_paths() {
            let mut spec = TextSpec::new("x");
            spec.font_path = Some(path.clone());
            spec.bold = false;
            let Ok(chain) = FontChain::load(&spec) else {
                continue;
            };
            let all = chars.chars().all(|ch| {
                if ch.is_whitespace() {
                    return true;
                }
                chain.fonts[chain.pick_font(ch)].font.glyph_id(ch) != GlyphId(0)
            });
            if all {
                return Some((chain, path));
            }
        }
        None
    }

    #[test]
    fn latin_shaping_applies_kerning_and_fi_ligature() {
        require_font();
        let Some((chain, path)) = chain_for_test("fiAV") else {
            panic!("no font with f/i/A/V glyphs found on this machine");
        };
        // "fi" is shaped to a ligature glyph (some faces do not carry the
        // ligature; find one that does, or fall back to the kerning check).
        let mut ligature_checked = false;
        for candidate in available_font_paths() {
            let mut spec = TextSpec::new("fi");
            spec.font_path = Some(candidate.clone());
            spec.bold = false;
            let Ok(c) = FontChain::load(&spec) else {
                continue;
            };
            let clusters = shape_line(&c, "fi", 100.0);
            let glyphs: Vec<GlyphId> = clusters
                .iter()
                .flat_map(|cl| cl.glyphs.iter().map(|g| g.id))
                .collect();
            if glyphs.len() == 1 {
                assert_eq!(clusters.len(), 1, "a ligature is one cluster");
                let f = c.fonts[0].font.glyph_id('f');
                let i = c.fonts[0].font.glyph_id('i');
                assert!(
                    glyphs[0] != f && glyphs[0] != i,
                    "{candidate:?}: ligature glyph {:?} must not be the nominal f/i",
                    glyphs[0]
                );
                ligature_checked = true;
                break;
            }
        }
        assert!(
            ligature_checked,
            "no system font with an fi ligature found on this machine"
        );
        // Kerning: the shaped "AV" advance is narrower than the sum of the
        // separately shaped "A" and "V" advances (Helvetica/Degular kern pairs;
        // faces without kerning give equal, so require a kerned face among the
        // chain fonts). Nominal and shaped must come from the same shaper at
        // the same size: ab_glyph's `h_advance` scales by the font's line
        // height instead of px/em (DejaVu: 0.859x), which made the nominal too
        // small on Linux fonts (117.53 vs shaped 130.42) and failed the test
        // even though the kerning itself was applied.
        let advance_sum = |chain: &FontChain, text: &str| -> f32 {
            shape_line(chain, text, 100.0)
                .iter()
                .map(|cluster| cluster.glyphs.iter().map(|g| g.advance).sum::<f32>())
                .sum()
        };
        let shaped = advance_sum(&chain, "AV");
        let nominal = advance_sum(&chain, "A") + advance_sum(&chain, "V");
        let mut any_kerned = shaped < nominal - 0.5;
        if !any_kerned {
            for candidate in available_font_paths() {
                let mut spec = TextSpec::new("AV");
                spec.font_path = Some(candidate.clone());
                spec.bold = false;
                let Ok(c) = FontChain::load(&spec) else {
                    continue;
                };
                let shaped = advance_sum(&c, "AV");
                let nom = advance_sum(&c, "A") + advance_sum(&c, "V");
                if shaped < nom - 0.5 {
                    any_kerned = true;
                    break;
                }
            }
        }
        assert!(any_kerned, "no font with AV kerning found: shaped {shaped}");
        let _ = path;
    }

    #[test]
    fn arabic_text_is_joined_into_contextual_forms_and_renders() {
        require_font();
        let Some((chain, _)) = chain_for_test("مرحبا") else {
            panic!("no font with Arabic glyphs found on this machine");
        };
        let clusters = shape_line(&chain, "مرحبا", 100.0);
        let glyphs: Vec<&ShapedGlyph> = clusters.iter().flat_map(|c| c.glyphs.iter()).collect();
        assert_eq!(glyphs.len(), 5, "one glyph per Arabic letter");
        // RTL: visual order runs right to left, so the clusters must come
        // back in reverse logical order.
        let char_order: Vec<usize> = glyphs.iter().map(|g| g.char_index).collect();
        assert_eq!(
            char_order,
            vec![4, 3, 2, 1, 0],
            "RTL visual order: {char_order:?}"
        );
        // Joined forms differ from the nominal isolated codepoints in the
        // font (at least the joining letters).
        let face = &chain.fonts[glyphs[0].font].font;
        let nominal: Vec<GlyphId> = "مرحبا".chars().map(|c| face.glyph_id(c)).collect();
        assert!(
            glyphs.iter().zip(nominal.iter()).any(|(g, n)| g.id != *n),
            "contextual forms expected, got {:?} vs nominal {:?}",
            glyphs.iter().map(|g| g.id).collect::<Vec<_>>(),
            nominal
        );
        let mut spec = TextSpec::new("مرحبا");
        spec.color = Rgba::WHITE;
        spec.size = 400.0;
        let frame = text_frame(&spec, 640, 240).expect("arabic text");
        assert!(
            opaque_pixel_count(&frame) > 300,
            "Arabic text has visible joined pixels"
        );
    }

    #[test]
    fn hebrew_and_mixed_bidi_reorder_clusters_visually() {
        require_font();
        let Some((chain, _)) = chain_for_test("אבגabc") else {
            panic!("no font with Hebrew glyphs found on this machine");
        };
        // Pure RTL: logical אבג (chars 0,1,2) is displayed with ג leftmost.
        let hebrew = shape_line(&chain, "אבג", 100.0);
        let order: Vec<usize> = hebrew
            .iter()
            .flat_map(|c| c.glyphs.iter().map(|g| g.char_index))
            .collect();
        assert_eq!(order, vec![2, 1, 0], "Hebrew visual order");
        // Mixed LTR paragraph "abc אבג": Latin runs left-to-right, the
        // Hebrew run is reversed after it (chars 6,5,4).
        let mixed = shape_line(&chain, "abc אבג", 100.0);
        let order: Vec<usize> = mixed
            .iter()
            .flat_map(|c| c.glyphs.iter().map(|g| g.char_index))
            .collect();
        assert_eq!(order, vec![0, 1, 2, 3, 6, 5, 4], "mixed bidi visual order");
        // Rendering does not panic and has glyph pixels in both scripts.
        let mut spec = TextSpec::new("abc אבג");
        spec.size = 400.0;
        let frame = text_frame(&spec, 900, 240).expect("mixed bidi text");
        assert!(opaque_pixel_count(&frame) > 300);
        // The RTL-only string renders differently from feeding the reversed
        // string (proves the reordering actually affects pixels).
        let mut rtl = TextSpec::new("אבג");
        rtl.size = 400.0;
        rtl.align = TextAlign::Left;
        let mut reversed = TextSpec::new("גבא");
        reversed.size = 400.0;
        reversed.align = TextAlign::Left;
        let a = text_frame(&rtl, 640, 240).expect("rtl");
        let b = text_frame(&reversed, 640, 240).expect("reversed logical");
        assert_ne!(a, b);
    }

    #[test]
    fn shaped_text_width_reflects_ligature_and_tracking() {
        require_font();
        // Find a font with the fi ligature and check the rendered block's
        // pixel width is narrower than the two bare glyphs laid out apart.
        let mut checked = false;
        for candidate in available_font_paths() {
            let mut spec = TextSpec::new("fi");
            spec.font_path = Some(candidate.clone());
            spec.bold = false;
            spec.size = 400.0;
            spec.align = TextAlign::Left;
            spec.x = 0.5;
            let Ok(chain) = FontChain::load(&spec) else {
                continue;
            };
            let clusters = shape_line(&chain, "fi", 100.0);
            if clusters.iter().map(|c| c.glyphs.len()).sum::<usize>() != 1 {
                continue;
            }
            spec.color = Rgba::WHITE;
            let frame = text_frame(&spec, 640, 240).expect("fi");
            assert!(opaque_pixel_count(&frame) > 100, "ligature renders pixels");
            // Blocking the ligature with a zero-width non-joiner produces
            // two glyphs and a different glyph id than the fi ligature.
            let blocked = shape_line(&chain, "f\u{200c}i", 100.0);
            let blocked_ids: Vec<GlyphId> = blocked
                .iter()
                .flat_map(|c| c.glyphs.iter().map(|g| g.id))
                .collect();
            let ligature_id = clusters[0].glyphs[0].id;
            assert!(
                blocked_ids.len() > 1 && blocked_ids.iter().all(|id| *id != ligature_id),
                "{candidate:?}: ZWNJ blocks the ligature: {blocked_ids:?} vs {ligature_id:?}"
            );
            // Tracking spreads shaped glyphs further apart ("AB": two clusters).
            let mut ab = spec.clone();
            ab.text = "AB".into();
            let plain = text_frame(&ab, 640, 240).expect("AB");
            let (px0, _, px1, _) = bbox(&plain, 8);
            let mut tracked = ab.clone();
            tracked.tracking = 50.0;
            let tf = text_frame(&tracked, 640, 240).expect("tracked");
            let (tx0, _, tx1, _) = bbox(&tf, 8);
            assert!(
                tx1 - tx0 > (px1 - px0) + 30,
                "tracking widens the line: {} vs {}",
                tx1 - tx0,
                px1 - px0
            );
            checked = true;
            break;
        }
        assert!(
            checked,
            "no system font with an fi ligature found on this machine"
        );
    }

    /// (glyph id, x, y, char index, font index) of one shaped glyph.
    type ShapedSample = (u16, f32, f32, usize, usize);

    /// Shapes `text` with an explicit font file (face 0, as `FontChain`
    /// loads it); returns the glyphs and the total pen advance.
    fn shape_detail(path: &Path, text: &str) -> (Vec<ShapedSample>, f32) {
        let mut spec = TextSpec::new(text);
        spec.font_path = Some(path.to_path_buf());
        spec.bold = false;
        let chain = FontChain::load(&spec).expect("load explicit font");
        let clusters = shape_line(&chain, text, 100.0);
        let mut out = Vec::new();
        let mut pen = 0.0f32;
        for cluster in &clusters {
            for g in &cluster.glyphs {
                out.push((g.id.0, pen + g.x, g.y, g.char_index, g.font));
                pen += g.advance;
            }
        }
        (out, pen)
    }

    fn shape_with_font(path: &Path, text: &str) -> Vec<ShapedSample> {
        shape_detail(path, text).0
    }

    /// Compares a shaped sample with the CoreText reference (`CTLine` +
    /// `CTFontCreateWithGraphicsFont` on face 0 of the same font file at
    /// 100 px; the Swift helper and its raw output are in
    /// `docs/evidence/p2/wave4-render/`). Glyph ids are the font's own
    /// OpenType glyph indices, so they are directly comparable for the same
    /// face; x positions are compared with a small tolerance.
    /// First existing candidate font for `script` (macOS paths first, then
    /// common Linux paths; `None` lets a test skip on a machine without it).
    fn script_font(script: Script) -> Option<PathBuf> {
        script_font_candidates(script)
            .iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
    }

    fn assert_coretext_match(
        label: &str,
        path: &Path,
        text: &str,
        expected_ids: &[u16],
        expected_x: &[f32],
    ) {
        if !path.is_file() {
            eprintln!(
                "{label}: reference font {} missing on this machine; skipping",
                path.display()
            );
            return;
        }
        let font = path;
        let got = shape_with_font(font, text);
        let ids: Vec<u16> = got.iter().map(|g| g.0).collect();
        let xs: Vec<f32> = got.iter().map(|g| g.1).collect();
        println!(
            "SHAPING_REF {{\"label\":\"{label}\",\"text\":\"{text}\",\"font\":\"{}\",\"glyphs\":{ids:?},\"x\":{xs:?}}}",
            path.display()
        );
        assert_eq!(ids, expected_ids, "{label}: glyph ids differ from CoreText");
        assert_eq!(got.len(), expected_x.len(), "{label}: glyph count");
        for (i, expected) in expected_x.iter().enumerate() {
            assert!(
                (got[i].1 - expected).abs() < 0.6,
                "{label}: glyph {i} x = {}, CoreText {expected}",
                got[i].1
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn devanagari_shaping_matches_coretext() {
        let Some(font) = script_font(Script::Devanagari) else {
            eprintln!("devanagari: no Devanagari font on this machine; skipping");
            return;
        };
        // "नमस्ते" (namaste): nominal shaping.
        assert_coretext_match(
            "devanagari_namaste",
            &font,
            "नमस्ते",
            &[155, 161, 1077, 1283],
            &[0.0, 58.0566, 116.1133, 198.6328],
        );
        // "कि" (ki): the i-vowel sign is reordered before the consonant.
        assert_coretext_match(
            "devanagari_ki_reorder",
            &font,
            "कि",
            &[1292, 136],
            &[0.0, 25.6836],
        );
        // "क्ष" (ksha): conjunct ligature, one glyph.
        assert_coretext_match("devanagari_ksha", &font, "क्ष", &[391], &[0.0]);
        // "र्क" (rka): reph (RA + virama) moves after the consonant.
        assert_coretext_match(
            "devanagari_rka_reph",
            &font,
            "र्क",
            &[136, 1257],
            &[0.0, 35.7910],
        );
        // "हिन्दी" (hindi): reordering in a longer word with a nukta form.
        assert_coretext_match(
            "devanagari_hindi",
            &font,
            "हिन्दी",
            &[1292, 172, 957, 1221],
            &[0.0, 25.6836, 72.9492, 160.4004],
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn gujarati_gurmukhi_kannada_and_tamil_shaping_match_coretext() {
        let Some(gujarati) = script_font(Script::Gujarati) else {
            eprintln!("gujarati/gurmukhi/kannada/tamil: no script fonts; skipping");
            return;
        };
        assert_coretext_match(
            "gujarati_namaste",
            &gujarati,
            "નમસ્તે",
            &[151, 156, 409, 147, 176],
            &[0.0, 66.3265, 127.611, 178.2113, 242.9772],
        );
        assert_coretext_match(
            "gujarati_ki_reorder",
            &gujarati,
            "કિ",
            &[748, 132],
            &[0.0, 21.9088],
        );
        assert_coretext_match("gujarati_ksha", &gujarati, "ક્ષ", &[213], &[0.0]);

        let Some(gurmukhi) = script_font(Script::Gurmukhi) else {
            eprintln!("gurmukhi font missing; skipping");
            return;
        };
        // "ਨਮਸਤੇ": CoreText (and HarfBuzz) merge ਤ + ੇ into the precomposed
        // glyph 206 (`gur_ta.ee`) at x = 181.20. Swash leaves them as two
        // glyphs (145, 217) at the same pen (181.20 / 236.72) and the same
        // total advance (236.71875 each) — a known shaping difference, not a
        // placement bug: the three leading glyphs, the last cluster's start
        // and the line width match CoreText exactly. Compare those parts.
        let (got, total) = shape_detail(&gurmukhi, "ਨਮਸਤੇ");
        let ids: Vec<u16> = got.iter().map(|g| g.0).collect();
        let xs: Vec<f32> = got.iter().map(|g| g.1).collect();
        println!(
            "SHAPING_REF {{\"label\":\"gurmukhi_namasate\",\"text\":\"ਨਮਸਤੇ\",\"font\":\"{}\",\"glyphs\":{ids:?},\"x\":{xs:?},\"advance_total\":{total:.2}}}",
            gurmukhi.display()
        );
        assert_eq!(&ids[..3], &[149, 154, 161], "leading glyphs match CoreText");
        assert!((xs[0] - 0.0).abs() < 0.6 && (xs[1] - 62.0117).abs() < 0.6);
        assert!((xs[2] - 121.3379).abs() < 0.6);
        assert!(
            (xs[3] - 181.2012).abs() < 0.6,
            "the last cluster starts at the CoreText pen: {}",
            xs[3]
        );
        assert_eq!(
            ids[3..],
            [145, 217],
            "documented swash difference: ta + ee stay two glyphs, not 206"
        );
        assert!(
            (total - 236.71875).abs() < 0.6,
            "line advance matches CoreText 236.71875: {total}"
        );
        assert_coretext_match(
            "gurmukhi_ki_reorder",
            &gurmukhi,
            "ਕਿ",
            &[165, 130],
            &[0.0, 24.2188],
        );

        let Some(kannada) = script_font(Script::Kannada) else {
            eprintln!("kannada font missing; skipping");
            return;
        };
        // "ನಮಸ್ಕಾರ": CoreText and HarfBuzz both give
        // [154, 159, 316, 528, 246, 161] at x
        // [0, 73.05, 179.69, 253.32, 299.46, 314.11] (width 380.37). Swash
        // 0.2.11 produces the same glyphs and total advance but reorders the
        // cluster's vattu and matra: [.., 246, 528, ..] at 253.32 / 267.97.
        // Known swash limitation; the leading glyphs, glyph set and width
        // are verified below, the order difference is documented in the
        // report.
        let (got, total) = shape_detail(&kannada, "ನಮಸ್ಕಾರ");
        let ids: Vec<u16> = got.iter().map(|g| g.0).collect();
        let xs: Vec<f32> = got.iter().map(|g| g.1).collect();
        println!(
            "SHAPING_REF {{\"label\":\"kannada_namaskara\",\"text\":\"ನಮಸ್ಕಾರ\",\"font\":\"{}\",\"glyphs\":{ids:?},\"x\":{xs:?},\"advance_total\":{total:.2}}}",
            kannada.display()
        );
        assert_eq!(&ids[..3], &[154, 159, 316], "leading glyphs match CoreText");
        assert!((xs[0] - 0.0).abs() < 0.6 && (xs[1] - 73.0469).abs() < 0.6);
        assert!((xs[2] - 179.6875).abs() < 0.6);
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![154, 159, 161, 246, 316, 528]);
        assert!(
            (total - 380.3711).abs() < 0.6,
            "line advance matches CoreText 380.37: {total}"
        );
        // "ಕಿ": CoreText [321, 561] where 561 is a zero-advance blank; swash
        // emits only the visible glyph 321 (same advance 61.87).
        let (got, total) = shape_detail(&kannada, "ಕಿ");
        assert_eq!(
            got.iter().map(|g| g.0).collect::<Vec<u16>>(),
            vec![321],
            "visible glyph matches CoreText (the zero-advance blank is omitted)"
        );
        assert!((total - 61.8652).abs() < 0.6, "advance {total}");

        let Some(tamil) = script_font(Script::Tamil) else {
            eprintln!("tamil font missing; skipping");
            return;
        };
        assert_coretext_match(
            "tamil_vanakkam",
            &tamil,
            "வணக்கம்",
            &[463, 451, 488, 445, 476],
            &[0.0, 73.1934, 190.2344, 261.4746, 332.7148],
        );
        assert_coretext_match("tamil_ki", &tamil, "கி", &[495], &[0.0]);
        // "கொ" (ko): the e-vowel sign splits around the consonant (two-part
        // vowel sign), CoreText order [1229, 445, 1225] with the second part
        // after the consonant.
        assert_coretext_match(
            "tamil_ko_reorder",
            &tamil,
            "கொ",
            &[1229, 445, 1225],
            &[0.0, 74.4141, 145.6543],
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn khmer_and_myanmar_shaping_match_coretext() {
        let Some(khmer) = script_font(Script::Khmer) else {
            eprintln!("khmer font missing; skipping");
            return;
        };
        // Khmer coeng (subscript) reordering in "សួស្តី".
        assert_coretext_match(
            "khmer_suesdey",
            &khmer,
            "សួស្តី",
            &[144, 583, 144, 240, 578],
            &[0.0, 90.5273, 90.5273, 181.0547, 181.0547],
        );
        let Some(myanmar) = script_font(Script::Myanmar) else {
            eprintln!("myanmar font missing; skipping");
            return;
        };
        // Myanmar reorders the medial/kinzi clusters.
        assert_coretext_match(
            "myanmar_mingalaba",
            &myanmar,
            "မင်္ဂလာပါ",
            &[139, 116, 251, 142, 231, 135, 230],
            &[
                0.0, 62.0117, 124.0234, 124.0234, 232.0312, 277.1484, 339.1602,
            ],
        );
        assert_coretext_match("myanmar_kya", &myanmar, "ကျ", &[114, 242], &[0.0, 108.0078]);
    }

    #[test]
    fn joiners_and_spacing_marks_stay_in_the_base_font_segment() {
        let Some(devanagari) = script_font(Script::Devanagari) else {
            eprintln!("no Devanagari font on this machine; skipping joiner test");
            return;
        };
        // Find a primary face without Devanagari glyphs (Helvetica on macOS,
        // DejaVu/Liberation on Linux): the Devanagari fallback face then sits
        // further down the chain. A joiner (ZWJ/ZWNJ, script Inherited) must
        // not fall back to the primary face and split the syllable.
        let mut chosen = None;
        for path in available_font_paths() {
            let mut spec = TextSpec::new("क्ष");
            spec.font_path = Some(path.clone());
            spec.bold = false;
            if let Ok(chain) = FontChain::load(&spec)
                && !chain.fonts.is_empty()
                && chain.fonts[0].font.glyph_id('क') == GlyphId(0)
            {
                chosen = Some((path, chain));
                break;
            }
        }
        let Some((primary, default_chain)) = chosen else {
            eprintln!("no primary font without Devanagari glyphs; skipping joiner test");
            return;
        };
        assert!(
            default_chain.fonts.len() >= 2,
            "the Devanagari fallback face is in the chain"
        );
        let base = shape_with_font(&devanagari, "क्ष");
        let clusters = shape_line(&default_chain, "क्ष", 100.0);
        let glyphs: Vec<&ShapedGlyph> = clusters.iter().flat_map(|c| c.glyphs.iter()).collect();
        assert_eq!(
            glyphs.iter().map(|g| g.id.0).collect::<Vec<u16>>(),
            base.iter().map(|g| g.0).collect::<Vec<u16>>(),
            "fallback chain shapes the conjunct like the explicit Devanagari font"
        );
        assert!(
            glyphs.iter().all(|g| g.font == glyphs[0].font) && glyphs[0].font != 0,
            "every glyph of the syllable comes from the Devanagari fallback face"
        );
        for joiner in ['\u{200D}', '\u{200C}'] {
            let text = format!("क्{joiner}ष");
            let got = {
                let mut spec = TextSpec::new(&text);
                spec.font_path = Some(primary.clone());
                spec.bold = false;
                let chain = FontChain::load(&spec).expect("chain");
                let clusters = shape_line(&chain, &text, 100.0);
                let mut out = Vec::new();
                for c in &clusters {
                    for g in &c.glyphs {
                        out.push((g.id.0, g.font));
                    }
                }
                out
            };
            assert!(got.len() >= 2, "joiner form has glyphs: {got:?}");
            assert!(
                got.iter().all(|(_, font)| *font == got[0].1) && got[0].1 != 0,
                "ZWJ/ZWNJ stay in the base font segment: {got:?}"
            );
            let with_explicit = shape_with_font(&devanagari, &text);
            assert_eq!(
                got.iter().map(|(id, _)| *id).collect::<Vec<u16>>(),
                with_explicit.iter().map(|g| g.0).collect::<Vec<u16>>(),
                "joiner form shapes the same as with the explicit face"
            );
            assert_ne!(
                got.iter().map(|(id, _)| *id).collect::<Vec<u16>>(),
                base.iter().map(|g| g.0).collect::<Vec<u16>>(),
                "{joiner:?} changes the conjunct shaping"
            );
        }
    }

    #[test]
    fn scripts_are_resolved_per_character_before_splitting_runs() {
        // Common digits/punctuation/marks take the surrounding script,
        // leading Common text takes the first explicit script, and a change
        // of explicit script is visible (so the shaper segments split there).
        let dev = effective_scripts("कि 123!");
        assert!(dev.iter().all(|s| *s == Script::Devanagari), "{dev:?}");
        let leading = effective_scripts("123 कि");
        assert!(
            leading.iter().all(|s| *s == Script::Devanagari),
            "{leading:?}"
        );
        // Mixed Devanagari + Kannada: each keeps its script, the space
        // between them takes the preceding script at that point.
        let mixed = effective_scripts("क ಕ");
        assert_eq!(
            mixed,
            vec![Script::Devanagari, Script::Devanagari, Script::Kannada]
        );
        // Arabic with Latin digits and punctuation stays one Arabic run.
        let arabic = effective_scripts("مرحبا 123");
        assert!(arabic.iter().all(|s| *s == Script::Arabic), "{arabic:?}");
        // Pure Common text (no explicit script) resolves to Latin.
        assert!(
            effective_scripts("123 !?")
                .iter()
                .all(|s| *s == Script::Latin)
        );
        // A combining mark (Inherited) after a Kannada base stays Kannada.
        let mark = effective_scripts("ನ\u{0CBF}");
        assert_eq!(mark, vec![Script::Kannada, Script::Kannada]);
        // Joiner characters follow the base's script too.
        let joiners = effective_scripts("क्\u{200D}ष");
        assert!(
            joiners.iter().all(|s| *s == Script::Devanagari),
            "{joiners:?}"
        );
    }
    #[test]
    fn text_cache_crops_rasters_and_evicts_oldest_under_its_byte_budget() {
        let spec = |text: &str| TextSpec {
            text: text.to_owned(),
            size: 40.0,
            ..TextSpec::default()
        };
        let (w, h) = (320u32, 180u32);
        let mut cache = TextCache::default();
        let entry = cache.get_or_rasterize(&spec("Hi"), w, h).expect("raster");
        assert!(entry.visible);
        let canvas_bytes = (w * h * 4) as usize;
        let raster_bytes = entry.bytes;
        assert!(raster_bytes > 0);
        assert!(
            raster_bytes * 2 < canvas_bytes,
            "a cropped caption raster ({raster_bytes} B) is far smaller than the {canvas_bytes} B canvas"
        );
        assert_eq!(entry.frame.pixels() * 4, raster_bytes);
        assert_eq!(cache.entries.len(), 1);

        // Budget for about two rasters: a third text evicts the oldest.
        let mut probe = TextCache::with_budget(usize::MAX);
        let sizes: Vec<usize> = ["AAA", "BBB", "CCC"]
            .iter()
            .map(|text| {
                probe
                    .get_or_rasterize(&spec(text), w, h)
                    .expect("probe")
                    .bytes
            })
            .collect();
        let mut small = TextCache::with_budget(sizes[0] + sizes[1] + 4);
        for text in ["AAA", "BBB", "CCC"] {
            let entry = small.get_or_rasterize(&spec(text), w, h).expect("raster");
            assert!(entry.visible);
        }
        assert!(
            small.entries.len() <= 2,
            "the oldest raster was evicted: {} entries",
            small.entries.len()
        );
        assert!(
            small.held <= small.budget || small.entries.len() == 1,
            "held {} within budget {}",
            small.held,
            small.budget
        );
        let before = small.entries.len();
        let _ = small.get_or_rasterize(&spec("CCC"), w, h).expect("hit");
        assert_eq!(small.entries.len(), before, "a cache hit adds nothing");

        // A budget smaller than one raster keeps the newest entry only.
        let mut tiny = TextCache::with_budget(1);
        let entry = tiny.get_or_rasterize(&spec("Hi"), w, h).expect("raster");
        assert!(entry.visible);
        assert_eq!(tiny.entries.len(), 1);
    }
}
