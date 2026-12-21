//! Transparent overlay decoding with FFmpeg's command-line binary: ProRes
//! 4444 and other alpha-carrying streams decode to BGRA with their real
//! alpha channel, and HEVC-with-alpha is capability-checked at decode time —
//! if FFmpeg hands back an alpha channel it is used; if the decoder returns
//! an opaque picture the fallback is recorded in the returned note (no silent
//! claim of transparency).
//!
//! FFmpeg is only run as a subprocess (never linked), so the product's
//! licence terms do not change (`docs/ARCHITECTURE.md` §4.6, §8).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::error::{RenderError, Result};
use crate::frame::{Frame, checked_bgra_len};

/// What the file's video stream says about transparency.
#[derive(Clone, Debug, PartialEq)]
pub struct AlphaProbe {
    pub codec: String,
    pub pix_fmt: String,
    pub width: u32,
    pub height: u32,
    /// The stream's pixel format carries an alpha plane (ProRes 4444's
    /// `yuva444p*`, RGBA/BGRA, …).
    pub alpha_format: bool,
    /// The stream is HEVC and either its format or its metadata signals
    /// alpha (Apple's HEVC-with-alpha).
    pub hevc_alpha_signal: bool,
    pub note: Option<String>,
}

/// A decoded frame plus whether its alpha channel was really used.
#[derive(Clone, Debug)]
pub struct DecodedAlphaFrame {
    pub frame: Frame,
    /// True when the stream carries alpha and the decoded alpha channel was
    /// taken as the frame's transparency.
    pub alpha_used: bool,
    /// Set when an alpha stream was expected but FFmpeg decoded it opaque
    /// (HEVC alpha on a decoder without alpha output), naming the fallback.
    pub note: Option<String>,
}

/// What this FFmpeg build's decoder list says about HEVC-with-alpha. The
/// `-decoders` list has no alpha column: FFmpeg 8.1's native `hevc` decoder
/// outputs `yuva420p` for an HEVC-with-alpha stream (encoded with an alpha
/// plane, e.g. `hevc_videotoolbox -pix_fmt ayuv`), but its name contains no
/// "alpha". So `Unknown` is the honest answer for a plain `hevc` decoder;
/// [`decode_frame_with_probe`] inspects the decoded alpha samples and is
/// authoritative.
#[derive(Clone, Debug, PartialEq)]
pub enum HevcAlphaSupport {
    Supported,
    Unknown { reason: String },
    Unsupported { reason: String },
}

fn ffprobe_path(ffmpeg: &Path) -> PathBuf {
    ffmpeg
        .parent()
        .map(|dir| dir.join("ffprobe"))
        .unwrap_or_else(|| PathBuf::from("ffprobe"))
}

/// True for pixel formats that carry an alpha plane.
pub fn pix_fmt_has_alpha(pix_fmt: &str) -> bool {
    let pf = pix_fmt.to_ascii_lowercase();
    pf.starts_with("yuva")
        || pf.starts_with("ya8")
        || pf.starts_with("ya16")
        || pf.contains("rgba")
        || pf.contains("bgra")
        || pf.contains("argb")
        || pf.contains("abgr")
        || pf.contains("gbrap")
        || pf.starts_with("pal8")
}

/// The pixel format FFmpeg's decoder actually outputs for `path`, read from
/// the `-f null -` output stream description (e.g. `yuva420p` for HEVC with
/// an alpha plane, `yuv420p` for ordinary HEVC). ffprobe reports the encoded
/// stream's `yuv420p` for Apple HEVC-with-alpha, and pixel values cannot
/// decide: an alpha stream's first frame may be fully opaque. The decoder
/// output format is what shows whether an alpha plane exists.
pub fn decoder_output_pix_fmt(path: &Path, ffmpeg: &Path) -> Result<String> {
    let abs = std::path::absolute(path)
        .map_err(|e| RenderError::Decode(format!("resolving {}: {e}", path.display())))?;
    // Ask for the level explicitly: the `Output #` stream summary with the
    // decoder's pixel format is an `info`-level line, and the default level
    // is not something to rely on.
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "info", "-nostdin", "-i"])
        .arg(&abs)
        .args(["-map", "0:v:0", "-frames:v", "1", "-f", "null", "-"])
        .output()
        .map_err(|e| RenderError::Decode(format!("running {}: {e}", ffmpeg.display())))?;
    if !output.status.success() {
        return Err(RenderError::Decode(format!(
            "ffmpeg decode probe of {} failed: {}",
            abs.display(),
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_output_video_pix_fmt(&stderr).ok_or_else(|| {
        RenderError::Decode(format!(
            "could not read the decoder output pixel format for {}",
            abs.display()
        ))
    })
}

/// Reads the decoder's output pixel format from `ffmpeg -loglevel info`
/// stderr: the `Video:` stream line inside the `Output #` section, e.g.
/// `Stream #0:0: Video: wrapped_avframe, yuva420p, 320x240, q=2-31` →
/// `yuva420p`; `Stream #0:0: Video: rawvideo (BGRA / 0x41524742), bgra` →
/// `bgra`. `None` when no output video stream is described.
fn parse_output_video_pix_fmt(stderr: &str) -> Option<String> {
    let mut in_output = false;
    for line in stderr.lines() {
        if line.starts_with("Output #") {
            in_output = true;
            continue;
        }
        if in_output
            && line.trim_start().starts_with("Stream #")
            && let Some((_, after)) = line.split_once("Video:")
            && let Some((_, format_part)) = after.trim().split_once(',')
        {
            let format = format_part
                .trim()
                .split(['(', ','])
                .next()
                .unwrap_or("")
                .trim();
            if !format.is_empty() {
                return Some(format.to_string());
            }
        }
    }
    None
}

/// Reads the first video stream's codec, pixel format, size and any
/// alpha_mode side data with `ffprobe`.
pub fn probe_alpha(path: &Path, ffmpeg: &Path) -> Result<AlphaProbe> {
    let probe = ffprobe_path(ffmpeg);
    // Absolute paths keep a file named "-foo.mov" from being parsed as an
    // ffprobe/ffmpeg option.
    let abs = std::path::absolute(path)
        .map_err(|e| RenderError::Decode(format!("resolving {}: {e}", path.display())))?;
    let output = Command::new(&probe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_streams",
            "-select_streams",
            "v:0",
        ])
        .arg(&abs)
        .output()
        .map_err(|e| RenderError::Decode(format!("running {}: {e}", probe.display())))?;
    if !output.status.success() {
        return Err(RenderError::Decode(format!(
            "ffprobe failed on {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| RenderError::Decode(format!("unreadable ffprobe JSON: {e}")))?;
    let stream = json
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|s| s.first())
        .ok_or_else(|| RenderError::Decode(format!("{} has no video stream", path.display())))?;
    let codec = stream
        .get("codec_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let pix_fmt = stream
        .get("pix_fmt")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let width = stream.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
    let height = stream.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
    let alpha_format = pix_fmt_has_alpha(&pix_fmt);
    let mut side_alpha = false;
    if let Some(side) = stream.get("side_data_list").and_then(Value::as_array) {
        for item in side {
            let text = item.to_string().to_ascii_lowercase();
            if text.contains("alpha") {
                side_alpha = true;
            }
        }
    }
    let codec_tag = stream
        .get("codec_tag_string")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let hevc_alpha_signal = codec == "hevc" && (alpha_format || side_alpha);
    let mut note = None;
    if codec == "hevc" && (codec_tag == "hvc1" || codec_tag == "hev1") && !hevc_alpha_signal {
        // Apple's HEVC-with-alpha keeps its alpha in a second layer that an
        // FFmpeg build without alpha support does not report. Try decoding
        // before claiming anything (see decode_frame_with_alpha).
        note = Some(
            "HEVC stream: checking at decode time whether FFmpeg outputs an alpha channel".into(),
        );
    }
    Ok(AlphaProbe {
        codec,
        pix_fmt,
        width,
        height,
        alpha_format,
        hevc_alpha_signal,
        note,
    })
}

/// What this FFmpeg build's decoder list says about HEVC alpha. The
/// authoritative check is [`decode_frame_with_alpha`] on an actual clip:
/// this is the cheap pre-check and the documented reason when the fallback
/// applies.
pub fn hevc_alpha_capability(ffmpeg: &Path) -> HevcAlphaSupport {
    let output = match Command::new(ffmpeg)
        .args(["-hide_banner", "-decoders"])
        .output()
    {
        Ok(out) => out,
        Err(e) => {
            return HevcAlphaSupport::Unsupported {
                reason: format!("cannot run ffmpeg -decoders: {e}"),
            };
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut names = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if let (Some(flags), Some(name)) = (fields.next(), fields.next())
            && flags.starts_with('V')
            && name.to_ascii_lowercase().contains("hevc")
        {
            names.push(name.to_string());
        }
    }
    if names.is_empty() {
        return HevcAlphaSupport::Unsupported {
            reason: "this ffmpeg has no HEVC decoder".into(),
        };
    }
    // A decoder explicitly naming alpha is an affirmative signal; a plain
    // `hevc` decoder is not a negative one (FFmpeg 8.1 decodes HEVC with an
    // alpha plane to yuva420p, see the module docs). Only the decoded alpha
    // samples can decide.
    if names
        .iter()
        .any(|n| n.to_ascii_lowercase().contains("alpha"))
    {
        HevcAlphaSupport::Supported
    } else {
        HevcAlphaSupport::Unknown {
            reason: format!(
                "this ffmpeg's HEVC decoder list [{}] does not report alpha output; the decoded frames' alpha channel decides",
                names.join(", ")
            ),
        }
    }
}

/// Decodes one frame at `time` seconds (0 for the first) into BGRA, with
/// real alpha when FFmpeg outputs one. `-ss` before `-i` gives accurate
/// seeking for transcoding (FFmpeg decodes from the preceding keyframe and
/// discards); `-frames:v 1` yields one frame.
pub fn decode_frame_with_alpha(path: &Path, time: f64, ffmpeg: &Path) -> Result<DecodedAlphaFrame> {
    let probe = probe_alpha(path, ffmpeg)?;
    decode_frame_with_probe(path, time, ffmpeg, &probe, None)
}

/// Same as [`decode_frame_with_alpha`] with a cached probe and optional
/// cached HEVC capability result, so a multi-frame overlay layer runs
/// `ffprobe`/`-decoders` once instead of once per frame.
pub(crate) fn decode_frame_with_probe(
    path: &Path,
    time: f64,
    ffmpeg: &Path,
    probe: &AlphaProbe,
    hevc_support: Option<&HevcAlphaSupport>,
) -> Result<DecodedAlphaFrame> {
    let abs = std::path::absolute(path)
        .map_err(|e| RenderError::Decode(format!("resolving {}: {e}", path.display())))?;
    let (w, h) = (probe.width, probe.height);
    if w == 0 || h == 0 {
        return Err(RenderError::Decode(format!(
            "{} has zero-sized video stream",
            abs.display()
        )));
    }
    let expected = checked_bgra_len(w, h).ok_or_else(|| {
        RenderError::Decode(format!(
            "{} is {w}x{h}, above the 16384 px / 64 MP frame limit",
            abs.display()
        ))
    })?;
    let mut command = Command::new(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if time > 0.0 && time.is_finite() {
        command.args(["-ss", &format!("{time:.6}")]);
    }
    command
        .arg("-i")
        .arg(&abs)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
    let output = command
        .output()
        .map_err(|e| RenderError::Decode(format!("running {}: {e}", ffmpeg.display())))?;
    if !output.status.success() {
        return Err(RenderError::Decode(format!(
            "ffmpeg decode of {} failed: {}",
            abs.display(),
            String::from_utf8_lossy(&output.stderr).trim_end()
        )));
    }
    if output.stdout.len() < expected {
        return Err(RenderError::Decode(format!(
            "ffmpeg returned {} bytes for {}x{} {} (expected {expected})",
            output.stdout.len(),
            w,
            h,
            abs.display()
        )));
    }
    let rgba = &output.stdout[..expected];
    let has_alpha_values = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
    let alpha_expected = probe.alpha_format || probe.hevc_alpha_signal || probe.codec == "hevc";
    let mut note = None;
    let alpha_used;
    if probe.codec == "hevc" {
        if has_alpha_values {
            alpha_used = true;
            note = Some("HEVC alpha decoded by FFmpeg and used".into());
        } else {
            alpha_used = false;
            let reason = match hevc_support {
                Some(HevcAlphaSupport::Supported) => {
                    "HEVC decoder advertises alpha, but this frame's alpha channel was fully opaque"
                        .to_string()
                }
                Some(HevcAlphaSupport::Unknown { reason })
                | Some(HevcAlphaSupport::Unsupported { reason }) => reason.clone(),
                None => match hevc_alpha_capability(ffmpeg) {
                    HevcAlphaSupport::Supported => {
                        "HEVC decoder advertises alpha, but this frame's alpha channel was fully opaque"
                            .to_string()
                    }
                    HevcAlphaSupport::Unknown { reason }
                    | HevcAlphaSupport::Unsupported { reason } => reason,
                },
            };
            note = Some(format!(
                "HEVC alpha not supported by this ffmpeg decoder: {reason}; falling back to opaque"
            ));
        }
    } else if probe.alpha_format || probe.hevc_alpha_signal {
        alpha_used = true;
        if !has_alpha_values {
            note = Some("alpha stream decoded but every alpha sample is 255 (opaque frame)".into());
        }
    } else {
        alpha_used = false;
        if alpha_expected {
            note = Some("stream has no alpha format; decoded opaque".into());
        }
    }
    // RGBA bytes → BGRA frame.
    let mut data = vec![0u8; expected];
    for (src, dst) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(data.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }
    let frame = Frame::from_bgra(w, h, data)
        .ok_or_else(|| RenderError::Decode("decoded frame size mismatch".into()))?;
    Ok(DecodedAlphaFrame {
        frame,
        alpha_used,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::BlendMode;
    use crate::frame::Rgba;

    fn require_ffmpeg() -> PathBuf {
        editroom_export::locate_ffmpeg()
            .expect("ffmpeg not found: alpha decoding tests require ffmpeg on the gate machine")
    }

    fn fixture_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editroom-render-alpha-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("fixture dir");
        dir
    }

    #[test]
    fn pix_fmt_alpha_detection_matches_known_formats() {
        for alpha in [
            "yuva444p10le",
            "yuva420p",
            "rgba",
            "bgra",
            "argb",
            "gbrap",
            "ya8",
            "pal8",
        ] {
            assert!(pix_fmt_has_alpha(alpha), "{alpha}");
        }
        for opaque in ["yuv420p", "yuv422p10le", "gray", "nv12", "yuvj420p"] {
            assert!(!pix_fmt_has_alpha(opaque), "{opaque}");
        }
    }

    #[test]
    fn prores_4444_alpha_decodes_and_composites_with_real_transparency() {
        let ffmpeg = require_ffmpeg();
        let dir = fixture_dir("prores-decode");
        let file = dir.join("alpha_prores.mov");
        // 64x64 ProRes 4444 with 50% alpha (yuva444p10le).
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red@0.5:s=64x64:d=0.4:r=10,format=rgba",
                "-c:v",
                "prores_ks",
                "-profile:v",
                "4",
                "-pix_fmt",
                "yuva444p10le",
                "-vendor",
                "apl0",
            ])
            .arg(&file)
            .status()
            .expect("run ffmpeg prores encode");
        assert!(
            status.success(),
            "prores_ks encode failed (ffmpeg prerequisite for this test)"
        );
        let probe = probe_alpha(&file, &ffmpeg).expect("probe prores");
        assert_eq!(probe.codec, "prores");
        assert!(
            probe.alpha_format,
            "ProRes 4444 pix_fmt carries alpha: {}",
            probe.pix_fmt
        );
        let decoded = decode_frame_with_alpha(&file, 0.0, &ffmpeg).expect("decode prores");
        assert!(decoded.alpha_used, "ProRes alpha must be used");
        let centre = decoded.frame.get(32, 32);
        assert!((centre.a - 0.5).abs() < 0.08, "alpha ~50%: {:?}", centre);
        assert!(centre.r > 0.9 && centre.b < 0.1, "red overlay: {centre:?}");
        // Composite over opaque blue: 50% red over blue → purple.
        let mut base = Frame::filled(64, 64, Rgba::new(0.0, 0.0, 1.0, 1.0));
        base.composite_over(&decoded.frame, 1.0, BlendMode::Normal);
        let out = base.get(32, 32);
        assert!(
            (out.r - 0.5).abs() < 0.12 && (out.b - 0.5).abs() < 0.12,
            "50% red over blue blends to purple: {out:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Encodes a 64x64 50%-red alpha clip with `hevc_videotoolbox`.
    /// With `-pix_fmt ayuv` (alpha plane kept) FFmpeg 8.1's native HEVC
    /// decoder outputs yuva420p and decodes the real alpha; `-pix_fmt
    /// yuv420p` drops the alpha at encode time and yields an opaque stream.
    fn encode_hevc_fixture(ffmpeg: &Path, file: &Path, pix_fmt: &str) -> bool {
        Command::new(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red@0.5:s=64x64:d=0.5:r=10,format=rgba",
                "-c:v",
                "hevc_videotoolbox",
                "-alpha_quality",
                "0.75",
                "-pix_fmt",
                pix_fmt,
                "-tag:v",
                "hvc1",
            ])
            .arg(file)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[test]
    fn hevc_alpha_with_alpha_plane_decodes_and_composites_with_real_transparency() {
        let ffmpeg = require_ffmpeg();
        let dir = fixture_dir("hevc-alpha-usable");
        let file = dir.join("alpha_hevc_ayuv.mov");
        let encoded = encode_hevc_fixture(&ffmpeg, &file, "ayuv");
        if !encoded {
            eprintln!(
                "hevc_videotoolbox cannot encode an alpha plane on this ffmpeg; ProRes 4444 is the fallback path (prores_4444_alpha_decodes_and_composites_with_real_transparency)"
            );
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let probe = probe_alpha(&file, &ffmpeg).expect("probe hevc alpha");
        assert_eq!(probe.codec, "hevc");
        let decoded = decode_frame_with_alpha(&file, 0.0, &ffmpeg).expect("decode hevc alpha");
        assert!(
            decoded.alpha_used,
            "FFmpeg's HEVC decoder outputs the alpha plane as yuva420p: {decoded:?}"
        );
        let centre = decoded.frame.get(32, 32);
        assert!((centre.a - 0.5).abs() < 0.1, "HEVC alpha ~50%: {centre:?}");
        assert!(centre.r > 0.9 && centre.b < 0.1, "red overlay: {centre:?}");
        assert!(
            decoded
                .note
                .as_deref()
                .is_some_and(|n| n.contains("HEVC alpha decoded")),
            "note says alpha was used: {:?}",
            decoded.note
        );
        // Composite over opaque blue: 50% red over blue -> purple.
        let mut base = Frame::filled(64, 64, Rgba::new(0.0, 0.0, 1.0, 1.0));
        base.composite_over(&decoded.frame, 1.0, BlendMode::Normal);
        let out = base.get(32, 32);
        assert!(
            (out.r - 0.5).abs() < 0.15 && (out.b - 0.5).abs() < 0.15,
            "50% red HEVC overlay over blue blends to purple: {out:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hevc_alpha_without_an_alpha_plane_records_the_opaque_fallback() {
        let ffmpeg = require_ffmpeg();
        let dir = fixture_dir("hevc-opaque");
        let file = dir.join("opaque_hevc.mov");
        let encoded = encode_hevc_fixture(&ffmpeg, &file, "yuv420p");
        if !encoded {
            // No VideoToolbox encoder: fall back to any HEVC encoder if present.
            let status = Command::new(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=red:s=64x64:d=0.4:r=10",
                    "-c:v",
                    "libx265",
                    "-pix_fmt",
                    "yuv420p",
                    "-tag:v",
                    "hvc1",
                ])
                .arg(&file)
                .status()
                .expect("run ffmpeg opaque hevc encode");
            assert!(
                status.success(),
                "no HEVC encoder available: ffmpeg prerequisite for this test"
            );
        }
        let capability = hevc_alpha_capability(&ffmpeg);
        assert!(
            !matches!(capability, HevcAlphaSupport::Supported),
            "a plain hevc decoder is Unknown, not Supported: {capability:?}"
        );
        let decoded = decode_frame_with_alpha(&file, 0.0, &ffmpeg).expect("decode hevc");
        let centre = decoded.frame.get(32, 32);
        assert!(!decoded.alpha_used, "no alpha plane: opaque fallback");
        assert_eq!(centre.a, 1.0, "fallback frame is opaque");
        let note = decoded.note.clone().expect("fallback note recorded");
        assert!(
            note.contains("HEVC alpha not supported") && note.contains("opaque"),
            "note explains fallback: {note}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hevc_alpha_overlay_composites_and_exports_with_the_alpha_kept() {
        let ffmpeg = require_ffmpeg();
        let dir = fixture_dir("hevc-export");
        let file = dir.join("alpha_hevc_ayuv.mov");
        if !encode_hevc_fixture(&ffmpeg, &file, "ayuv") {
            eprintln!("hevc_videotoolbox alpha unavailable; skipping HEVC-alpha export test");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        use crate::compositor::Compositor;
        use crate::media::MediaProvider;
        use crate::spec::{ExportOptions, RenderLayer, RenderSpec};
        let mut spec = RenderSpec::new(64, 64, 10.0);
        spec.duration = 0.3;
        spec.layers.push(RenderLayer::solid(
            "base",
            Rgba::new(0.0, 0.0, 1.0, 1.0),
            0.0,
            0.3,
        ));
        spec.layers.push(RenderLayer::media(
            "overlay",
            file.to_string_lossy().into_owned(),
            0.0,
            0.3,
        ));
        let mut comp = Compositor::new(spec.clone()).expect("comp");
        let mut provider = MediaProvider::new(Some(ffmpeg.clone()));
        let frame = comp.render_frame(0.0, &mut provider).expect("frame");
        let p = frame.get(32, 32);
        assert!(
            (p.r - 0.5).abs() < 0.15 && (p.b - 0.5).abs() < 0.15,
            "50% red HEVC overlay over blue blends: {p:?}"
        );
        assert!(
            !provider.notes().iter().any(|n| n.contains("opaque")),
            "no opaque fallback note: {:?}",
            provider.notes()
        );
        // Export the composed frame and read it back: the blend (not opaque
        // red) is in the file.
        let out = dir.join("hevc_alpha_export.mp4");
        let options = ExportOptions {
            ffmpeg: Some(ffmpeg.clone()),
            ..ExportOptions::default()
        };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let report = crate::export::export_composed(
            &spec,
            &mut provider,
            &out,
            &options,
            &mut |_| {},
            &cancel,
        )
        .expect("export");
        assert_eq!(report.frames, 3);
        let diff = crate::export::compare_exported_frame(&ffmpeg, &out, 64, 64, 0.0, &frame)
            .expect("compare");
        assert!(diff < 12.0, "exported alpha composite diff: {diff:.3}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prores_4444_overlay_composites_through_media_provider_and_compositor() {
        let ffmpeg = require_ffmpeg();
        let dir = fixture_dir("prores-overlay");
        let file = dir.join("overlay_prores.mov");
        let status = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red@0.5:s=32x32:d=0.3:r=10,format=rgba",
                "-c:v",
                "prores_ks",
                "-profile:v",
                "4",
                "-pix_fmt",
                "yuva444p10le",
                "-vendor",
                "apl0",
            ])
            .arg(&file)
            .status()
            .expect("ffmpeg prores");
        assert!(
            status.success(),
            "prores_ks encode failed (ffmpeg prerequisite for this test)"
        );
        use crate::compositor::Compositor;
        use crate::media::MediaProvider;
        use crate::spec::{RenderLayer, RenderSpec};
        let mut spec = RenderSpec::new(32, 32, 10.0);
        spec.layers.push(RenderLayer::solid(
            "base",
            Rgba::new(0.0, 0.0, 1.0, 1.0),
            0.0,
            0.3,
        ));
        spec.layers.push(RenderLayer::media(
            "overlay",
            file.to_string_lossy().into_owned(),
            0.0,
            0.3,
        ));
        let mut comp = Compositor::new(spec).expect("comp");
        let mut provider = MediaProvider::new(Some(ffmpeg));
        let frame = comp.render_frame(0.0, &mut provider).expect("frame");
        let p = frame.get(16, 16);
        assert!(
            (p.r - 0.5).abs() < 0.15 && (p.b - 0.5).abs() < 0.15,
            "50% red ProRes overlay over blue blends: {p:?}"
        );
        assert!(
            provider.notes().is_empty(),
            "no fallback notes: {:?}",
            provider.notes()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opaque_prores_4444_wrong_input_errors_cleanly() {
        let ffmpeg = require_ffmpeg();
        let err = decode_frame_with_alpha(Path::new("/nonexistent/editroom.mov"), 0.0, &ffmpeg);
        assert!(matches!(err, Err(RenderError::Decode(_))));
    }
    #[test]
    fn output_video_pix_fmt_is_parsed_from_explicit_info_stderr() {
        // Real ffmpeg 8.x `-loglevel info` shape: decoder output shown as
        // `wrapped_avframe` with the output pixel format after the comma.
        let wrapped = concat!(
            "Input #0, mov,mp4, from 'clip.mov':\n",
            "  Duration: 00:00:01.00\n",
            "Output #0, null, to 'pipe:':\n",
            "  Metadata:\n    encoder         : Lavf61.7.100\n",
            "  Stream #0:0: Video: wrapped_avframe, yuva420p, 320x240, q=2-31, 30 fps, 30 tbn\n"
        );
        assert_eq!(
            parse_output_video_pix_fmt(wrapped).as_deref(),
            Some("yuva420p")
        );
        // The rawvideo/BGRA pipe output shape (with the parentheses before
        // the comma) resolves to the pixel format after the comma.
        let bgra = concat!(
            "Output #0, rawvideo, to 'pipe:':\n",
            "  Stream #0:0: Video: rawvideo (BGRA / 0x41524742), bgra, 320x240, q=2-31\n"
        );
        assert_eq!(parse_output_video_pix_fmt(bgra).as_deref(), Some("bgra"));
        // A progressive suffix is stripped at the parenthesis.
        let h264 = concat!(
            "Output #0, null, to 'pipe:':\n",
            "  Stream #0:0: Video: h264 (High), yuv420p(progressive), 640x360\n"
        );
        assert_eq!(parse_output_video_pix_fmt(h264).as_deref(), Some("yuv420p"));
        // Input lines and audio-only outputs are not the decoder's format.
        let audio_only = concat!(
            "Input #0, wav, from 'tone.wav':\n",
            "  Stream #0:0: Audio: pcm_s16le, 48000 Hz, stereo\n",
            "Output #0, null, to 'pipe:':\n",
            "  Stream #0:0: Audio: pcm_s16le, 48000 Hz, stereo\n"
        );
        assert_eq!(parse_output_video_pix_fmt(audio_only), None);
        assert_eq!(
            parse_output_video_pix_fmt("Stream #0:0: Video: h264, yuv420p"),
            None
        );
        assert_eq!(parse_output_video_pix_fmt(""), None);
    }
}
