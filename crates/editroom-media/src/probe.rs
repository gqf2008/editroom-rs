//! Probing: opening a file just far enough to report its streams' facts.
//!
//! Nothing here decodes; the codec parameters carry everything the inspector
//! and the import dialog need. FFmpeg types stay behind this module.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ffmpeg_next as ffmpeg;

use crate::error::{Error, Result};

/// A rational number, carried as num/den the way FFmpeg reports frame rates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: i32,
    pub den: i32,
}

impl Rational {
    /// The value as a plain f64 (`0.0` when `den` is 0).
    pub fn as_f64(&self) -> f64 {
        if self.den == 0 {
            0.0
        } else {
            f64::from(self.num) / f64::from(self.den)
        }
    }

    pub(crate) fn from_ffmpeg(rate: ffmpeg::Rational) -> Self {
        let reduced = rate.reduce();
        Rational {
            num: reduced.numerator(),
            den: reduced.denominator(),
        }
    }
}

/// Facts about a file's video stream.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    /// Decoder name, e.g. `"h264"`, `"hevc"`.
    pub codec: String,
    /// Codec profile, e.g. `"High"`; `"unknown"` when the format has none.
    pub profile: String,
    pub width: u32,
    pub height: u32,
    /// Pixel format name, e.g. `"yuv420p"` (the format the *decoder*
    /// outputs, which is what the conversion pipeline actually sees).
    pub pix_fmt: String,
    /// Nominal frame rate; `0/0` for VFR sources.
    pub frame_rate: Rational,
    /// Container rotation metadata: the clockwise angle (0/90/180/270) by
    /// which the raw decoded frame must be turned to display upright.
    /// Decoded frames handed out by this crate are already rotated.
    pub rotation_degrees: u16,
    /// `None` when the container does not state a frame count.
    pub frame_count: Option<u64>,
    /// `"bt709"`, `"bt601"`, `"bt2020"`, `"unknown"`…
    pub color_space: String,
    /// `"limited"`, `"full"` or `"unknown"`.
    pub color_range: String,
    /// Bits per pixel component (8 for 8-bit YUV, 10 for `yuv420p10le`…).
    pub bit_depth: u8,
}

/// Facts about a file's audio stream.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInfo {
    /// Decoder name, e.g. `"aac"`, `"pcm_s16le"`.
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Everything `probe` reports about one media file.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaInfo {
    pub path: PathBuf,
    /// Container (demuxer) name, e.g. `"mov,mp4,m4a,3gp,3g2,mj2"`.
    pub format: String,
    /// Duration of the whole file (max of what the container reports).
    pub duration: Duration,
    /// Total bitrate in bit/s; 0 when the container does not report one.
    pub bit_rate: u64,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
}

impl MediaInfo {
    /// Nominal fps of the video stream, if any and if known.
    pub fn fps(&self) -> Option<f64> {
        let video = self.video.as_ref()?;
        (video.frame_rate.num > 0 && video.frame_rate.den > 0).then(|| video.frame_rate.as_f64())
    }
}

/// Reads a file's stream facts without decoding anything.
///
/// Audio-only files (`.wav`, `.m4a`, `.aac`) probe fine: `video` is `None`.
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.is_file() {
        return Err(Error::NotFound(path.to_path_buf()));
    }
    let input = ffmpeg::format::input(path).map_err(|error| Error::Probe(error.to_string()))?;

    let mut info = MediaInfo {
        path: path.to_path_buf(),
        format: input.format().name().to_owned(),
        duration: secs_from_avtime(input.duration()),
        bit_rate: input.bit_rate().max(0) as u64,
        video: None,
        audio: None,
    };

    for stream in input.streams() {
        let parameters = stream.parameters();
        // `avcodec_parameters_to_context` fills width/height/format/
        // colorspace/range straight from the container; opening the decoder
        // wrapper is how the typed accessors reach them, and nothing is
        // decoded (P0 spike A, `Probe::read`).
        let context =
            ffmpeg::codec::Context::from_parameters(parameters.clone()).map_err(|error| {
                Error::Probe(format!(
                    "codec parameters for stream {}: {error}",
                    stream.index()
                ))
            })?;
        match parameters.medium() {
            ffmpeg::media::Type::Video => {
                if info.video.is_some() {
                    continue; // report the best video stream only
                }
                let video = context.decoder().video().map_err(|error| {
                    Error::Probe(format!("video stream {}: {error}", stream.index()))
                })?;
                info.video = Some(VideoInfo {
                    codec: decoder_name(parameters.id()),
                    profile: profile_name(video.profile()),
                    width: video.width(),
                    height: video.height(),
                    pix_fmt: pixel_format_name(video.format()),
                    frame_rate: Rational::from_ffmpeg(stream.avg_frame_rate()),
                    rotation_degrees: rotation_of(&parameters, stream.index()),
                    frame_count: (stream.frames() > 0).then(|| stream.frames() as u64),
                    color_space: color_space_name(video.color_space()),
                    color_range: color_range_name(video.color_range()),
                    bit_depth: bit_depth_of(video.format()),
                });
            }
            ffmpeg::media::Type::Audio => {
                if info.audio.is_some() {
                    continue;
                }
                let audio = context.decoder().audio().map_err(|error| {
                    Error::Probe(format!("audio stream {}: {error}", stream.index()))
                })?;
                info.audio = Some(AudioInfo {
                    codec: decoder_name(parameters.id()),
                    sample_rate: audio.rate(),
                    channels: audio.channels(),
                });
            }
            _ => {}
        }
    }
    Ok(info)
}

fn secs_from_avtime(ticks: i64) -> Duration {
    const AV_TIME_BASE: f64 = 1_000_000.0;
    let secs = (ticks.max(0) as f64) / AV_TIME_BASE;
    Duration::try_from_secs_f64(secs).unwrap_or(Duration::ZERO)
}

/// The decoder's own name, e.g. `h264`, falling back to the codec id.
pub(crate) fn decoder_name(id: ffmpeg::codec::Id) -> String {
    ffmpeg::codec::decoder::find(id)
        .map(|codec| codec.name().to_owned())
        .unwrap_or_else(|| format!("{id:?}").to_lowercase())
}

/// `"H264(High)"` (the `Debug` form) becomes `"High"`.
fn profile_name(profile: ffmpeg::codec::Profile) -> String {
    let debug = format!("{profile:?}");
    debug
        .split_once('(')
        .map(|(_, inner)| inner.trim_end_matches(')').to_owned())
        .unwrap_or_else(|| debug.to_lowercase())
}

/// `YUV420P` (the `Debug` form of `format::Pixel`) becomes `yuv420p`.
pub(crate) fn pixel_format_name(format: ffmpeg::format::Pixel) -> String {
    format!("{format:?}").to_lowercase()
}

/// `"BT709"` → `"bt709"`; also folds the legacy 601 aliases together.
pub(crate) fn color_space_name(space: ffmpeg::color::Space) -> String {
    let name = match space {
        ffmpeg::color::Space::BT709 => "bt709",
        ffmpeg::color::Space::BT470BG | ffmpeg::color::Space::SMPTE170M => "bt601",
        ffmpeg::color::Space::BT2020NCL | ffmpeg::color::Space::BT2020CL => "bt2020",
        ffmpeg::color::Space::RGB => "rgb",
        _ => "unknown",
    };
    name.to_owned()
}

pub(crate) fn color_range_name(range: ffmpeg::color::Range) -> String {
    match range {
        ffmpeg::color::Range::JPEG => "full".to_owned(),
        ffmpeg::color::Range::MPEG => "limited".to_owned(),
        _ => "unknown".to_owned(),
    }
}

/// Bits per pixel *component* from the pixel format descriptor.
fn bit_depth_of(format: ffmpeg::format::Pixel) -> u8 {
    // SAFETY: `av_pix_fmt_desc_get` returns a pointer to libavutil's static
    // descriptor table for any valid `AVPixelFormat`, and `format::Pixel`'s
    // discriminants are exactly those values. We only read scalar fields.
    unsafe {
        let desc = ffmpeg::ffi::av_pix_fmt_desc_get(format.into());
        if desc.is_null() {
            return 0;
        }
        (*desc)
            .comp
            .iter()
            .map(|component| u8::try_from(component.depth).unwrap_or(0))
            .max()
            .unwrap_or(0)
    }
}

/// Container rotation metadata: what the display matrix says, normalized to
/// the clockwise degrees needed to show the raw frame upright.
///
/// The matrix (side data on the stream's codec parameters since FFmpeg 7.1)
/// describes the display transform in counter-clockwise degrees, so the
/// clockwise angle is `360 - ccw`. Streams without a matrix report 0.
fn rotation_of(parameters: &ffmpeg::codec::Parameters, stream_index: usize) -> u16 {
    // SAFETY: `parameters` owns a valid `AVCodecParameters` for as long as we
    // hold it; we read its side-data table and a scalar field, both under the
    // same borrow. `av_packet_side_data_get` only walks that table.
    unsafe {
        let par = parameters.as_ptr();
        let side_data = ffmpeg::ffi::av_packet_side_data_get(
            (*par).coded_side_data,
            (*par).nb_coded_side_data,
            ffmpeg::ffi::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        if side_data.is_null() || (*side_data).size < 9 * 4 {
            return 0;
        }
        let matrix = (*side_data).data as *const i32;
        let ccw = ffmpeg::ffi::av_display_rotation_get(matrix);
        if ccw.is_nan() {
            eprintln!(
                "editroom-media: stream {stream_index} has a singular display matrix; treating as unrotated"
            );
            return 0;
        }
        // Round to the nearest quarter turn, then normalize to 0/90/180/270.
        let quarter = ((ccw / 90.0).round() as i64).rem_euclid(4);
        let clockwise = (4 - quarter).rem_euclid(4);
        (clockwise * 90) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_as_f64_and_zero_den() {
        assert_eq!(
            Rational {
                num: 30000,
                den: 1001
            }
            .as_f64(),
            29.97002997002997
        );
        assert_eq!(Rational { num: 30, den: 1 }.as_f64(), 30.0);
        assert_eq!(Rational { num: 1, den: 0 }.as_f64(), 0.0);
    }

    #[test]
    fn color_and_range_names_cover_the_common_cases() {
        assert_eq!(color_space_name(ffmpeg::color::Space::BT709), "bt709");
        assert_eq!(color_space_name(ffmpeg::color::Space::SMPTE170M), "bt601");
        assert_eq!(color_space_name(ffmpeg::color::Space::BT2020NCL), "bt2020");
        assert_eq!(
            color_space_name(ffmpeg::color::Space::Unspecified),
            "unknown"
        );
        assert_eq!(color_range_name(ffmpeg::color::Range::JPEG), "full");
        assert_eq!(color_range_name(ffmpeg::color::Range::MPEG), "limited");
        assert_eq!(
            color_range_name(ffmpeg::color::Range::Unspecified),
            "unknown"
        );
    }

    /// A missing file is `NotFound`, not an FFmpeg error string.
    #[test]
    fn probe_of_a_missing_file_is_not_found() {
        let error = probe(Path::new("/nonexistent/editroom-rs/no-such-file.mp4")).unwrap_err();
        assert!(matches!(error, Error::NotFound(_)), "{error:?}");
    }
}
