//! Video decoding: the seekable `VideoDecoder`, thumbnails and filmstrips.
//!
//! Pipeline (P0 spike A, `docs/ARCHITECTURE.md` §4.1): demux → libavcodec
//! (frame threads) → `sws_scale` to BGRA → row-wise pack, already rotated
//! into display orientation. FFmpeg types stay inside this module.

use std::time::Duration;

use ffmpeg_next as ffmpeg;
use ffmpeg_next::codec::threading;
use ffmpeg_next::color::{Range, Space};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::software::scaling::{self, flag::Flags as ScalingFlags};

use crate::error::{Error, Result, is_retryable};
use crate::frame::BgraFrame;
use crate::probe::{MediaInfo, probe};

/// Which decoder path was asked for. Step 1 ships `Software` only; a
/// `VideoToolbox` request is honoured by falling back to software (the
/// reason is retrievable), so callers can already write backend-agnostic
/// code. The real FFmpeg-VideoToolbox hwaccel lands with the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoBackend {
    Software,
    VideoToolbox,
}

/// A seekable video decoder. `open` once, then `next_frame` for sequential
/// playback or `frame_at`/`seek` for scrubbing. Every frame handed out is
/// full-size BGRA in display orientation.
///
/// All FFmpeg resources are owned by this struct and released deterministically
/// on drop (`avcodec_free_context` / `avformat_close_input` via the wrapper
/// types' `Drop`) — nothing waits for process exit.
pub struct VideoDecoder {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::video::Video,
    stream_index: usize,
    /// Seconds per tick of the stream's time base.
    sec_per_tick: f64,
    info: MediaInfo,
    requested_backend: VideoBackend,
    /// Why VideoToolbox is not in use, when it was requested; set either at
    /// open (device creation failed, hwaccel did not engage) or at the
    /// first decoded frame (frames came back as software).
    fallback_reason: Option<String>,
    /// `Some(true)` once frames have come back as hardware frames, `Some`
    /// overall once the hwaccel question is settled.
    hw_engaged: Option<bool>,
    /// Stream-level colour description, the fallback for hardware readback
    /// frames, which often lose the per-frame tagging.
    stream_space: Space,
    stream_full_range: bool,
    /// The scaler and the exact input description it was built for; rebuilt
    /// whenever a frame no longer matches (format, size or colour change).
    scaler: Option<scaling::Context>,
    scaler_key: ScalerKey,
    scratch: ffmpeg::frame::Video,
    rotation: u16,
    /// A frame decoded but not yet handed out (`frame_at` lookahead).
    pending: Option<ffmpeg::frame::Video>,
    /// Frames already out of libavcodec and waiting to be handed out in
    /// order. Frame threading buffers several frames; every `send_packet`
    /// must be followed by draining until EAGAIN or the decoder refuses
    /// input while packets read from the demuxer would be lost.
    ready: std::collections::VecDeque<ffmpeg::frame::Video>,
    /// The frame most recently handed out, kept so that scrubbing back into
    /// it — or asking again past the end of the stream — returns the same
    /// picture without re-decoding. One full-size frame of memory.
    shown: Option<BgraFrame>,
    /// pts (in stream ticks) of the last frame handed out.
    cursor: Option<i64>,
    /// The target `seek` last aimed at, so `frame_at` right after `seek`
    /// does not seek again.
    sought: Option<i64>,
    /// Set once the decoder has been flushed (EOF sent and drained).
    flushed: bool,
}

/// Everything that forces a scaler rebuild.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ScalerKey {
    format: Pixel,
    width: u32,
    height: u32,
    space: Space,
    full_range: bool,
    out_width: u32,
    out_height: u32,
}

impl VideoDecoder {
    /// Opens the file's video stream. With `VideoBackend::VideoToolbox` the
    /// decoder tries FFmpeg's hwaccel; when the device, the format callback
    /// or the decoder refuses (unsupported codec/profile/bit depth), it
    /// falls back to software and `fallback_reason()` explains why.
    pub fn open(path: &std::path::Path, backend: VideoBackend) -> Result<VideoDecoder> {
        let info = probe(path)?;
        if info.video.is_none() {
            return Err(Error::Unsupported(format!(
                "{} has no video stream",
                path.display()
            )));
        }

        let rotation = info.video.as_ref().map_or(0, |v| v.rotation_degrees);
        let mut fallback_reason: Option<String> = None;
        let mut hw_device: Option<crate::hw::HwDeviceGuard> = None;
        let thread_count = 0; // 0 = libavcodec decides (software path)

        if backend == VideoBackend::VideoToolbox {
            match crate::hw::HwDeviceGuard::videotoolbox() {
                Ok(device) => {
                    hw_device = Some(device);
                }
                Err(why) => {
                    fallback_reason = Some(format!("VideoToolbox unavailable: {why}"));
                }
            }
        }

        let input =
            ffmpeg::format::input(path).map_err(|error| Error::Decode(error.to_string()))?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or_else(|| Error::Unsupported(format!("{} has no video stream", path.display())))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        let sec_per_tick = if time_base.denominator() == 0 {
            1.0 / 90_000.0 // MPEG default; better than dividing by zero
        } else {
            f64::from(time_base.numerator()) / f64::from(time_base.denominator())
        };

        let mut context = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .map_err(|error| Error::Decode(format!("codec parameters: {error}")))?;
        // Frame threading must be set explicitly: the libavcodec default is
        // a single thread. `count: 0` means "let libavcodec decide". A
        // hardware decoder must run single-threaded (frame threading is
        // incompatible with hwaccel).
        context.set_threading(threading::Config {
            kind: threading::Type::Frame,
            count: thread_count,
        });
        if let Some(device) = hw_device.as_ref() {
            // Errors here mean the decoder never engages hardware; fall
            // back to the plain software path with the reason recorded.
            if let Err(why) = crate::hw::attach_hw_context(&mut context, device) {
                fallback_reason = Some(format!(
                    "VideoToolbox setup failed: {why}; decoding in software"
                ));
                hw_device = None;
                context.set_threading(threading::Config {
                    kind: threading::Type::Frame,
                    count: 0,
                });
            }
        }
        let decoder = context
            .decoder()
            .video()
            .map_err(|error| Error::Decode(format!("opening decoder: {error}")))?;
        // `sw_pix_fmt != NONE` means the hwaccel engaged during open.
        // NONE is not final: several decoders only call `get_format` with
        // the first frame; the convert path settles it there.
        let hw_engaged = hw_device
            .as_ref()
            .map(|_| crate::hw::hwaccel_engaged(&decoder))
            .filter(|engaged| *engaged);
        // Hardware readback frames often lose the per-frame colour tags;
        // keep the stream-level description as the fallback.
        let stream_space = decoder.color_space();
        let stream_full_range = decoder.color_range() == Range::JPEG;

        Ok(VideoDecoder {
            input,
            decoder,
            stream_index,
            sec_per_tick,
            info,
            requested_backend: backend,
            fallback_reason,
            hw_engaged,
            stream_space,
            stream_full_range,
            scaler: None,
            scaler_key: ScalerKey {
                format: Pixel::None,
                width: 0,
                height: 0,
                space: Space::Unspecified,
                full_range: false,
                out_width: 0,
                out_height: 0,
            },
            scratch: ffmpeg::frame::Video::empty(),
            rotation,
            pending: None,
            ready: std::collections::VecDeque::new(),
            shown: None,
            cursor: None,
            sought: None,
            flushed: false,
        })
    }

    /// The backend actually in use: `VideoToolbox` only when it was
    /// requested, the device was available, and the decoder engaged it.
    pub fn backend(&self) -> VideoBackend {
        match (self.requested_backend, self.fallback_reason.as_ref()) {
            (VideoBackend::Software, _) | (VideoBackend::VideoToolbox, Some(_)) => {
                VideoBackend::Software
            }
            (VideoBackend::VideoToolbox, None) => VideoBackend::VideoToolbox,
        }
    }

    /// Why the requested backend is not in use; `None` when it is.
    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    /// The facts `open` probed (container, streams, duration).
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// Seek to the keyframe at or immediately before `to`. The next
    /// `next_frame`/`frame_at` decodes from there.
    pub fn seek(&mut self, to: Duration) -> Result<()> {
        let micros = i64::try_from(to.as_micros()).unwrap_or(i64::MAX);
        // Backward seek (min..=target): avformat lands on a keyframe at or
        // before the target, never past it.
        self.input
            .seek(micros, ..micros)
            .map_err(|error| Error::Decode(format!("seek to {to:?}: {error}")))?;
        // Drop decoder-internal state so no stale frame from before the
        // seek leaks into the next result. The shown frame survives only
        // when the stream was fully drained already — then it *is* the
        // final frame, which a seek past the end must still return.
        let drained = self.flushed && self.pending.is_none() && self.ready.is_empty();
        self.decoder.flush();
        self.flushed = false;
        self.pending = None;
        self.ready.clear();
        if !drained {
            self.shown = None;
        }
        self.cursor = None;
        self.sought = Some(self.ticks_of(to.as_secs_f64()));
        Ok(())
    }

    /// Next frame in decode order; `None` after the end of the stream
    /// (flushed frames included before that).
    pub fn next_frame(&mut self) -> Result<Option<BgraFrame>> {
        let frame = match self.receive_next()? {
            Some(frame) => frame,
            None => return Ok(None),
        };
        self.cursor = frame.pts();
        let converted = self.convert(&frame, None, None)?;
        self.shown = Some(converted.clone());
        Ok(Some(converted))
    }

    /// `next_frame`, packing the pixels into a recycled buffer when it
    /// fits (the player's frame pool). Returns the buffer when nothing
    /// was decoded so the caller can keep it.
    pub(crate) fn next_frame_into(
        &mut self,
        buffer: Vec<u8>,
    ) -> Result<(Option<BgraFrame>, Vec<u8>)> {
        let frame = match self.receive_next()? {
            Some(frame) => frame,
            None => return Ok((None, buffer)),
        };
        self.cursor = frame.pts();
        let converted = self.convert(&frame, None, Some(buffer))?;
        self.shown = Some(converted.clone());
        Ok((Some(converted), Vec::new()))
    }

    /// The frame shown at `to`: the last frame whose presentation interval
    /// covers it (`pts <= to < next pts`). Past the end of the stream this
    /// is the final frame; before the first frame, the first one.
    pub fn frame_at(&mut self, to: Duration) -> Result<BgraFrame> {
        let target = self.ticks_of(to.as_secs_f64());
        // Position: keep decoding forward when the cursor is at or before
        // the target (cheap scrubbing), otherwise seek. Right after `open`
        // or `seek` there is no cursor: only skip the seek when this exact
        // target was the one last seeked to.
        match self.cursor {
            Some(cursor) if cursor <= target => {}
            Some(_) => self.seek(to)?,
            None => match self.sought {
                Some(seeked) if seeked == target => {}
                _ => self.seek(to)?,
            },
        }

        let mut last: Option<ffmpeg::frame::Video> = None;
        let mut last_pts = 0i64;
        loop {
            let frame = match self.receive_next()? {
                Some(frame) => frame,
                None => break, // end of stream: `last` is the final frame
            };
            let pts = frame.pts().unwrap_or(last_pts);
            if pts <= target {
                last_pts = pts;
                last = Some(frame);
            } else {
                // First frame past the target: park it, the current `last`
                // is the frame that covers the target.
                self.pending = Some(frame);
                break;
            }
        }

        let frame = match last {
            Some(frame) => frame,
            None => {
                // No frame decoded past the current position. Either the
                // target lies in the interval of the frame already shown
                // (cursor at or before the target, stream drained or the
                // next frame is parked), or it lies before the first frame
                // (the parked first frame shows), or the stream has no
                // decodable frames at all.
                let covered_by_shown = matches!(
                    (self.shown.as_ref(), self.cursor),
                    (Some(_), Some(cursor)) if cursor <= target
                );
                if covered_by_shown && let Some(shown) = self.shown.clone() {
                    return Ok(shown);
                }
                match self.pending.take() {
                    Some(first) => {
                        self.cursor = first.pts();
                        let converted = self.convert(&first, None, None)?;
                        self.shown = Some(converted.clone());
                        return Ok(converted);
                    }
                    None => {
                        if let Some(shown) = self.shown.clone() {
                            // Asked again past the end of the stream: the
                            // shown frame is the final frame.
                            return Ok(shown);
                        }
                        return Err(Error::Decode(format!("no frame found at or before {to:?}")));
                    }
                }
            }
        };
        self.cursor = frame.pts();
        let converted = self.convert(&frame, None, None)?;
        self.shown = Some(converted.clone());
        Ok(converted)
    }

    /// Decodes and returns the next frame in stream order, transparently
    /// handing back parked lookahead frames and already-drained frames
    /// first. `None` means the stream is fully drained.
    fn receive_next(&mut self) -> Result<Option<ffmpeg::frame::Video>> {
        if let Some(frame) = self.pending.take() {
            return Ok(Some(frame));
        }
        if let Some(frame) = self.ready.pop_front() {
            return Ok(Some(frame));
        }
        if self.flushed {
            return Ok(None);
        }
        // Feed packets; after each one, drain everything libavcodec has
        // produced (EAGAIN on send means exactly that: drain now).
        while let Some((stream, packet)) = self.input.packets().next() {
            if stream.index() != self.stream_index {
                continue;
            }
            match self.decoder.send_packet(&packet) {
                Ok(()) => {}
                Err(error) if is_retryable(&error) => {}
                Err(error) => return Err(Error::Decode(format!("send_packet: {error}"))),
            }
            self.drain_into_ready()?;
            if let Some(frame) = self.ready.pop_front() {
                return Ok(Some(frame));
            }
        }
        // All packets read: flush the decoder so buffered frames come out
        // before EOF.
        self.decoder
            .send_eof()
            .map_err(|error| Error::Decode(format!("send_eof: {error}")))?;
        self.flushed = true;
        self.drain_into_ready()?;
        Ok(self.ready.pop_front())
    }

    /// Moves every frame libavcodec has ready now into the `ready` queue
    /// (EAGAIN ends the run). Must run after every `send_packet`, otherwise
    /// the decoder refuses further input and demuxed packets are lost.
    fn drain_into_ready(&mut self) -> Result<()> {
        loop {
            let mut frame = ffmpeg::frame::Video::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => self.ready.push_back(frame),
                Err(error) if is_retryable(&error) => return Ok(()),
                Err(error) => return Err(Error::Decode(format!("receive_frame: {error}"))),
            }
        }
    }

    fn ticks_of(&self, secs: f64) -> i64 {
        if self.sec_per_tick <= 0.0 {
            return 0;
        }
        (secs / self.sec_per_tick).round() as i64
    }

    fn secs_of_ticks(&self, ticks: i64) -> Duration {
        let secs = ticks as f64 * self.sec_per_tick;
        Duration::try_from_secs_f64(secs.max(0.0)).unwrap_or(Duration::ZERO)
    }

    /// YUV → BGRA through sws, packed row-wise and rotated into display
    /// orientation. `out_size` is `None` for the frame's own size (scrubbing,
    /// playback) or an explicit height for filmstrips (width follows the
    /// source ratio).
    fn convert(
        &mut self,
        frame: &ffmpeg::frame::Video,
        out_size: Option<u32>,
        mut buffer: Option<Vec<u8>>,
    ) -> Result<BgraFrame> {
        // Hardware frames are read back into system memory (NV12) before
        // the sws path; the first such frame settles the backend question.
        let software;
        let frame = if crate::hw::is_hw_frame(frame) {
            if self.hw_engaged.is_none() {
                self.hw_engaged = Some(true);
            }
            software = crate::hw::hw_frame_to_software(frame)?;
            &software
        } else {
            if self.hw_engaged.is_none()
                && self.requested_backend == VideoBackend::VideoToolbox
                && self.fallback_reason.is_none()
            {
                self.hw_engaged = Some(false);
                self.fallback_reason = Some(
                    "VideoToolbox was requested but this input decodes in software".to_owned(),
                );
            }
            frame
        };
        let (width, height) = (frame.width(), frame.height());
        if width == 0 || height == 0 {
            return Err(Error::Decode("decoded frame with zero size".to_owned()));
        }
        let (out_width, out_height) = match out_size {
            None => (width, height),
            Some(target_height) => {
                let scaled_width =
                    ((u64::from(width) * u64::from(target_height)) / u64::from(height)).max(1);
                (scaled_width as u32, target_height)
            }
        };
        let space = match frame.color_space() {
            Space::Unspecified => self.stream_space,
            tagged => tagged,
        };
        let full_range = if frame.color_range() == Range::Unspecified {
            self.stream_full_range
        } else {
            frame.color_range() == Range::JPEG
        };
        let key = ScalerKey {
            format: frame.format(),
            width,
            height,
            space,
            full_range,
            out_width,
            out_height,
        };
        if self.scaler.is_none() || self.scaler_key != key {
            let mut scaler = scaling::Context::get(
                frame.format(),
                width,
                height,
                Pixel::BGRA,
                out_width,
                out_height,
                ScalingFlags::BILINEAR,
            )
            .map_err(|error| Error::Decode(format!("creating scaler: {error}")))?;
            set_colorspace_details(&mut scaler, space, full_range);
            self.scaler = Some(scaler);
            self.scaler_key = key;
        }

        // Reuse the scratch frame across frames of the same output
        // description: re-allocating a 4K BGRA buffer per frame costs more
        // than the conversion itself. `run` re-allocates only when the
        // stored output no longer matches the scaler.
        if self.scratch.format() != out_pixel_of(&self.scaler_key)
            || self.scratch.width() != out_width
            || self.scratch.height() != out_height
        {
            self.scratch = ffmpeg::frame::Video::empty();
        }
        self.scaler
            .as_mut()
            .expect("scaler was just ensured")
            .run(frame, &mut self.scratch)
            .map_err(|error| Error::Decode(format!("sws_scale: {error}")))?;

        let rotation = self.rotation;
        let pts = self.secs_of_ticks(frame.pts().unwrap_or(0));
        let packed = match buffer.take() {
            Some(buffer) => BgraFrame::from_strided_bgra_into(
                buffer,
                self.scratch.data(0),
                self.scratch.stride(0),
                out_width,
                out_height,
                pts,
                rotation,
            ),
            None => BgraFrame::from_strided_bgra(
                self.scratch.data(0),
                self.scratch.stride(0),
                out_width,
                out_height,
                pts,
                rotation,
            ),
        };
        Ok(packed)
    }
}

/// The pixel format the current scaler writes (BGRA in practice); used to
/// decide whether the scratch frame can be reused.
fn out_pixel_of(key: &ScalerKey) -> Pixel {
    let _ = key;
    Pixel::BGRA
}

/// Tells swscale which YUV matrix and range the frames use. swscale defaults
/// to BT.601, so a BT.709-tagged HD source shifts saturated colours without
/// this; BT.2020 matters for 10-bit/HDR sources. BGRA output is full range.
/// Only SDR is handled: PQ/HLG tone mapping needs the GPU path (P1 keeps the
/// CPU path, `docs/ARCHITECTURE.md` §3.2).
fn set_colorspace_details(scaler: &mut scaling::Context, space: Space, full_range: bool) {
    use ffmpeg::ffi::{SWS_CS_BT2020, SWS_CS_DEFAULT, SWS_CS_ITU601, SWS_CS_ITU709};
    use ffmpeg::ffi::{sws_getCoefficients, sws_setColorspaceDetails};

    let table = match space {
        Space::BT709 => SWS_CS_ITU709,
        Space::BT2020NCL | Space::BT2020CL => SWS_CS_BT2020,
        Space::BT470BG | Space::SMPTE170M | Space::SMPTE240M | Space::FCC => SWS_CS_ITU601,
        _ => SWS_CS_DEFAULT,
    };
    let src_range = i32::from(full_range);
    let dst_range = 1; // BGRA is full range by construction
    // SAFETY: `sws_getCoefficients` returns libavutil's static coefficient
    // tables for known constants; `scaler` owns a valid `SwsContext` and the
    // call only updates its colour description.
    let status = unsafe {
        let src = sws_getCoefficients(table);
        let dst = sws_getCoefficients(SWS_CS_DEFAULT);
        sws_setColorspaceDetails(
            scaler.as_mut_ptr(),
            src,
            src_range,
            dst,
            dst_range,
            0,
            1 << 16,
            1 << 16,
        )
    };
    if status < 0 {
        // This is the one call that makes colours right; do not fail silently.
        eprintln!(
            "editroom-media: sws_setColorspaceDetails failed ({status}); colours will be off"
        );
    }
}

/// One frame as a thumbnail, shrunk to at most `max_width` wide.
pub fn thumbnail(path: &std::path::Path, at: Duration, max_width: u32) -> Result<BgraFrame> {
    let frame = VideoDecoder::open(path, VideoBackend::Software)?.frame_at(at)?;
    Ok(frame.scaled(max_width))
}

/// Evenly spaced frames over `[from, to]` (source time), at most
/// `max_frames` of them, from a single decode pass, each scaled to exactly
/// `height` pixels tall (width follows the source ratio). This is what a
/// timeline filmstrip renders from.
pub fn filmstrip(
    path: &std::path::Path,
    from: Duration,
    to: Duration,
    max_frames: usize,
    height: u32,
) -> Result<Vec<BgraFrame>> {
    if max_frames == 0 {
        return Ok(Vec::new());
    }
    let mut decoder = VideoDecoder::open(path, VideoBackend::Software)?;
    decoder.seek(from)?;
    let targets = filmstrip_targets(from, to, max_frames);
    let mut next_target = 0usize;
    let mut out: Vec<BgraFrame> = Vec::with_capacity(max_frames);
    let mut last: Option<ffmpeg::frame::Video> = None;
    loop {
        let frame = match decoder.receive_next()? {
            Some(frame) => frame,
            None => break,
        };
        let pts_secs = decoder.secs_of_ticks(frame.pts().unwrap_or_else(|| {
            last.as_ref()
                .and_then(|previous| previous.pts())
                .unwrap_or(0)
        }));
        // A target strictly before this frame's pts was covered by the
        // previous frame (or, before the first frame, by the first one).
        while next_target < targets.len() && targets[next_target] < pts_secs {
            let covering = match &last {
                Some(previous) => previous,
                None => &frame,
            };
            out.push(decoder.convert(covering, Some(height), None)?);
            next_target += 1;
        }
        last = Some(frame);
    }
    // Anything still open at end of stream shows the final frame.
    if let Some(final_frame) = &last {
        while next_target < targets.len() {
            out.push(decoder.convert(final_frame, Some(height), None)?);
            next_target += 1;
        }
    }
    if out.is_empty() {
        return Err(Error::Decode(format!(
            "filmstrip of {} found no frames",
            path.display()
        )));
    }
    Ok(out)
}

/// The `max_frames` evenly spaced target times over `[from, to]`, ends
/// included; `max_frames == 1` yields just `from`, and an empty or reversed
/// window repeats `from`.
fn filmstrip_targets(from: Duration, to: Duration, max_frames: usize) -> Vec<Duration> {
    if max_frames == 0 {
        return Vec::new();
    }
    if max_frames == 1 || to <= from {
        return vec![from; max_frames];
    }
    let span = to - from;
    (0..max_frames)
        .map(|i| {
            let fraction = i as f64 / (max_frames - 1) as f64;
            from + Duration::try_from_secs_f64(span.as_secs_f64() * fraction)
                .unwrap_or(Duration::ZERO)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Filmstrip target times: evenly spaced, ends included, strictly
    /// increasing; a single frame targets the window start.
    #[test]
    fn filmstrip_targets_are_even_and_inclusive() {
        let from = Duration::from_secs(0);
        let to = Duration::from_secs_f64(12.0);
        let targets = filmstrip_targets(from, to, 8);
        assert_eq!(targets.len(), 8);
        assert_eq!(targets[0], from);
        assert_eq!(targets[7], to);
        for pair in targets.windows(2) {
            assert!(pair[0] < pair[1]);
        }
        let single = filmstrip_targets(from, to, 1);
        assert_eq!(single, vec![from]);
    }

    /// A reversed or empty window degenerates to the window start.
    #[test]
    fn filmstrip_targets_of_a_reversed_window() {
        let from = Duration::from_secs_f64(5.0);
        let to = Duration::from_secs(1);
        assert_eq!(filmstrip_targets(from, to, 4), vec![from; 4]);
        assert!(filmstrip_targets(from, to, 0).is_empty());
    }
}
