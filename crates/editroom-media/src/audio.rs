//! Audio: waveforms, arbitrary-window f32 decode and output-format queries.
//!
//! The waveform mirrors the original's approach (`MediaStore.swift`,
//! `Waveform.read`): decode the audio once and sum it into fixed-length
//! buckets — `min`/`max`/`rms` per bucket, the tail bucket computed over
//! whatever samples it actually holds.

use std::path::Path;
use std::time::Duration;

use ffmpeg_next as ffmpeg;
use ffmpeg_next::channel_layout::ChannelLayout;
use ffmpeg_next::format::sample::Type as SampleType;

use crate::error::{Error, Result, is_retryable};

/// Per-second loudness profile of an audio stream. `min`/`max` are the
/// smallest and largest sample in each bucket (signed, so silence-free
/// ranges show), `rms` the root mean square. Amplitudes are the decoded
/// f32 range, nominally −1.0 … 1.0. `min`/`max`/`rms` all have
/// `peaks_per_second * seconds` entries (rounded up), the tail computed
/// over its actual samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Waveform {
    pub peaks_per_second: u32,
    pub min: Vec<f32>,
    pub max: Vec<f32>,
    pub rms: Vec<f32>,
}

/// A decoded span of audio: interleaved f32 samples (`frames * channels`
/// values) resampled to `sample_rate`; `start` is the source time of the
/// first sample.
#[derive(Clone, Debug, PartialEq)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
    pub start: Duration,
}

/// Decodes the audio in `[from, to]` (source time) to interleaved f32 at
/// `sample_rate`, keeping the source's channel count. `Pcm::start` reports
/// where the first sample really sits (lossy sources can start a frame
/// early; container edit lists are already applied by FFmpeg).
pub fn decode_audio(path: &Path, from: Duration, to: Duration, sample_rate: u32) -> Result<Pcm> {
    if sample_rate == 0 {
        return Err(Error::Audio("sample_rate must be > 0".to_owned()));
    }
    let mut decoder = AudioStream::open(path)?;
    decoder.seek(from)?;
    let channels = usize::from(decoder.channels);
    // One allocation for the window: without it `extend_from_slice` grows
    // and reallocates through 0.5-6 MB chunks, and macOS's malloc keeps the
    // freed large regions resident (measured: ~4 MB of RSS per window in a
    // loop of 60 s windows). The container duration caps the reservation
    // when `to` reaches past the end of the file.
    let mut expected_secs = to.saturating_sub(from).as_secs_f64();
    let container_us = decoder.input.duration();
    if container_us > 0 {
        let remaining = (container_us as f64 / 1_000_000.0 - from.as_secs_f64()).max(0.0);
        expected_secs = expected_secs.min(remaining);
    }
    let expected_frames = expected_secs * f64::from(sample_rate);
    let slack_frames = (sample_rate as usize / 8).max(4096);
    let capacity =
        ((expected_frames.ceil().max(0.0) as usize) + slack_frames).saturating_mul(channels.max(1));
    let mut samples: Vec<f32> = Vec::with_capacity(capacity);
    let mut start: Option<Duration> = None;
    while let Some(chunk) = decoder.next_chunk(sample_rate)? {
        if chunk.start >= to {
            break;
        }
        let (kept, first) = keep_within(&chunk, from, to, channels);
        // An entirely pre-window chunk keeps nothing; `start` must wait for
        // the chunk that actually contributes samples.
        if !kept.is_empty() && start.is_none() {
            start = Some(first);
        }
        samples.extend_from_slice(&kept);
        let frames = chunk.samples.len() / channels.max(1);
        let chunk_end = chunk.start
            + Duration::try_from_secs_f64(frames as f64 / f64::from(chunk.rate))
                .unwrap_or(Duration::ZERO);
        if chunk_end >= to {
            break;
        }
    }
    Ok(Pcm {
        sample_rate,
        channels: u16::try_from(channels).unwrap_or(0),
        samples,
        start: start.unwrap_or(from),
    })
}

/// Decodes the audio in `[from, to]` (source time) to interleaved **stereo**
/// f32 at `sample_rate`: like [`decode_audio`], then adapting whatever
/// channel layout the source has to two channels (mono is centred in both,
/// wider layouts are averaged and spread — see `convert_channels`). This is
/// the PCM feed the 48 kHz stereo audio mixer (`editroom-audio`) consumes;
/// the FFmpeg decoder and resampler are the same ones playback uses.
pub fn decode_audio_stereo(
    path: &Path,
    from: Duration,
    to: Duration,
    sample_rate: u32,
) -> Result<Pcm> {
    let pcm = decode_audio(path, from, to, sample_rate)?;
    let channels = usize::from(pcm.channels).max(1);
    let samples = convert_channels(&pcm.samples, channels, 2);
    Ok(Pcm {
        sample_rate: pcm.sample_rate,
        channels: 2,
        samples,
        start: pcm.start,
    })
}

/// One decoded, resampled span of audio and where it sits in the source,
/// handed out by [`AudioStream::next_chunk`]: interleaved f32 samples at
/// `rate` in the source's channel count.
pub struct AudioChunk {
    /// Source time of the first sample in `samples`.
    pub start: Duration,
    /// Sample rate of `samples` (the rate requested from
    /// [`AudioStream::next_chunk`]).
    pub rate: u32,
    /// Interleaved samples: `frames * source_channels` values.
    pub samples: Vec<f32>,
    /// Whether `start` is a real timestamp from the decoded frame (false
    /// for the resampler's flush output, which has no pts of its own).
    pub(crate) has_pts: bool,
}

/// Clips a chunk to `[from, to]`, returning the kept samples and the source
/// time of the first kept sample (sample-accurate: lossy seeks can start a
/// frame early, and the caller reports the truth via `Pcm::start`).
fn keep_within(
    chunk: &AudioChunk,
    from: Duration,
    to: Duration,
    channels: usize,
) -> (Vec<f32>, Duration) {
    let channels = channels.max(1);
    let rate = f64::from(chunk.rate);
    let window_end = to.saturating_sub(from).as_secs_f64();
    let mut first_time: Option<f64> = None;
    let mut kept: Vec<f32> = Vec::new();
    // Signed: a seek to `from` lands on the codec frame that covers it, so
    // the first chunk can start *before* `from`; its pre-roll samples have
    // t < 0 and are dropped below, and `first` reports where the kept
    // samples really start.
    let offset = chunk.start.as_secs_f64() - from.as_secs_f64();
    for frame_index in 0..chunk.samples.len().div_ceil(channels) {
        let t = offset + frame_index as f64 / rate;
        if t >= window_end {
            break;
        }
        let begin = frame_index * channels;
        let end = (begin + channels).min(chunk.samples.len());
        if t >= 0.0 {
            if first_time.is_none() {
                first_time = Some(t);
            }
            kept.extend_from_slice(&chunk.samples[begin..end]);
        }
    }
    let first =
        from + Duration::try_from_secs_f64(first_time.unwrap_or(0.0)).unwrap_or(Duration::ZERO);
    (kept, first)
}

/// Builds the waveform of the audio in `[from, to]`: `peaks_per_second`
/// buckets per second of source time.
pub fn waveform(
    path: &Path,
    from: Duration,
    to: Duration,
    peaks_per_second: u32,
) -> Result<Waveform> {
    if peaks_per_second == 0 {
        return Err(Error::Unsupported(
            "peaks_per_second must be at least 1".to_owned(),
        ));
    }
    let mut decoder = AudioStream::open(path)?;
    decoder.seek(from)?;
    let mut buckets = Buckets::new(peaks_per_second);
    while let Some(chunk) = decoder.next_chunk(decoder.rate)? {
        if chunk.start >= to {
            break;
        }
        buckets.push_chunk(&chunk, from, to);
    }
    buckets.finish()
}

/// Facts about the machine's default audio output device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDeviceInfo {
    /// The device's human-readable name.
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
}

/// The machine's default output device: name, sample rate and channel
/// count. Queries configuration only; nothing is opened or played.
pub fn default_output_device() -> Result<OutputDeviceInfo> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| Error::Audio("no default output device".to_owned()))?;
    let config = device
        .default_output_config()
        .map_err(|error| Error::Audio(format!("default output config: {error}")))?;
    let name = device
        .description()
        .map(|description| description.name().to_owned())
        .unwrap_or_else(|_| "default output".to_owned());
    Ok(OutputDeviceInfo {
        name,
        sample_rate: config.sample_rate(),
        channels: config.channels(),
    })
}

/// The sample rate and channel count of the machine's default output
/// device. Queries configuration only; nothing is played.
pub fn default_output_format() -> Result<(u32, u16)> {
    let device = default_output_device()?;
    Ok((device.sample_rate, device.channels))
}

/// Per-bucket loudness accumulators. Bucket `k` covers source time
/// `from + k * (1 / peaks_per_second)` onward; the tail bucket keeps only
/// its actual samples (like the original's `fill` accounting).
struct Buckets {
    peaks_per_second: u32,
    min: Vec<f32>,
    max: Vec<f32>,
    squares: Vec<f64>,
    counts: Vec<u64>,
}

impl Buckets {
    fn new(peaks_per_second: u32) -> Buckets {
        Buckets {
            peaks_per_second,
            min: Vec::new(),
            max: Vec::new(),
            squares: Vec::new(),
            counts: Vec::new(),
        }
    }

    fn push_chunk(&mut self, chunk: &AudioChunk, from: Duration, to: Duration) {
        let rate = f64::from(chunk.rate);
        let window_end = to.saturating_sub(from).as_secs_f64();
        // Samples before `from` are skipped (a seek lands on the codec frame
        // covering it, so the first chunk starts before `from`); everything
        // after is bucketed by its offset from `from` (plain arithmetic: no
        // per-sample Duration).
        let offset = chunk.start.as_secs_f64() - from.as_secs_f64();
        let pps = f64::from(self.peaks_per_second);
        for (i, value) in chunk.samples.iter().enumerate() {
            let t = offset + i as f64 / rate;
            if t >= window_end {
                break;
            }
            if t < 0.0 {
                continue;
            }
            let index = (t * pps) as usize;
            if self.min.len() <= index {
                // There is no gap between buckets, but a seek that lands
                // slightly late would skip one: pad with silence.
                while self.min.len() <= index {
                    self.min.push(0.0);
                    self.max.push(0.0);
                    self.squares.push(0.0);
                    self.counts.push(0);
                }
            }
            self.min[index] = self.min[index].min(*value);
            self.max[index] = self.max[index].max(*value);
            self.squares[index] += f64::from(*value) * f64::from(*value);
            self.counts[index] += 1;
        }
    }

    /// Folds the accumulators into the final waveform. Buckets that never
    /// saw a sample (padding, or a silent span the decoder skipped) report
    /// 0.0 across, which is what they are.
    fn finish(self) -> Result<Waveform> {
        if self.min.is_empty() {
            return Err(Error::Audio("no audio decoded for the waveform".to_owned()));
        }
        let rms = self
            .squares
            .iter()
            .zip(&self.counts)
            .map(|(sum, count)| {
                if *count == 0 {
                    0.0
                } else {
                    (sum / *count as f64).sqrt() as f32
                }
            })
            .collect();
        Ok(Waveform {
            peaks_per_second: self.peaks_per_second,
            min: self.min,
            max: self.max,
            rms,
        })
    }
}

/// One audio stream of a file, decodable span by span: open, seek, pull
/// resampled f32 chunks. Owns all FFmpeg resources; deterministic drop.
/// The player's mixer holds one per audible clip, and `editroom-export`
/// streams compressed clips with it through [`ClipAudioReader`].
pub struct AudioStream {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::audio::Audio,
    stream_index: usize,
    sec_per_tick: f64,
    /// Source sample rate and channel count.
    rate: u32,
    channels: u16,
    layout: ChannelLayout,
    resampler: Option<ffmpeg::software::resampling::Context>,
    /// What the resampler was built for (input format/layout/rate and the
    /// requested output rate); rebuilt when any of it changes.
    resampler_key: Option<(ffmpeg::format::Sample, ChannelLayout, u32, u32)>,
    /// Where the next resampled sample sits in the source (the resampler's
    /// flush output has no pts of its own).
    cursor: Duration,
    flushed: bool,
    /// Set by `seek`: the next chunk with a real pts may start before the
    /// seek target (the codec frame covering it) and keeps its start.
    preroll_pending: bool,
}

impl AudioStream {
    pub fn open(path: &Path) -> Result<AudioStream> {
        if !path.is_file() {
            return Err(Error::NotFound(path.to_path_buf()));
        }
        let input = ffmpeg::format::input(path).map_err(|error| Error::Audio(error.to_string()))?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .ok_or_else(|| Error::Unsupported(format!("{} has no audio stream", path.display())))?;
        let stream_index = stream.index();
        let time_base = stream.time_base();
        let sec_per_tick = if time_base.denominator() == 0 {
            1.0 / 90_000.0
        } else {
            f64::from(time_base.numerator()) / f64::from(time_base.denominator())
        };
        let context = ffmpeg::codec::Context::from_parameters(stream.parameters())
            .map_err(|error| Error::Audio(format!("codec parameters: {error}")))?;
        let decoder = context
            .decoder()
            .audio()
            .map_err(|error| Error::Audio(format!("opening decoder: {error}")))?;
        let channels = decoder.channels();
        if channels == 0 {
            return Err(Error::Audio(format!(
                "stream {stream_index} of {} reports zero channels",
                path.display()
            )));
        }
        let rate = decoder.rate();
        if rate == 0 {
            return Err(Error::Audio(format!(
                "stream {stream_index} of {} reports a zero sample rate",
                path.display()
            )));
        }
        Ok(AudioStream {
            input,
            decoder,
            stream_index,
            sec_per_tick,
            rate,
            channels,
            layout: layout_for(channels),
            resampler: None,
            resampler_key: None,
            cursor: Duration::ZERO,
            flushed: false,
            preroll_pending: false,
        })
    }

    /// The source's sample rate (before resampling).
    pub fn source_rate(&self) -> u32 {
        self.rate
    }

    /// The source's channel count (chunks keep this layout).
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Repositions the demuxer to the audio packet at or before `to` and
    /// resets the decoder. Sample-accurate placement happens on decode by
    /// trimming against packet timestamps.
    pub fn seek(&mut self, to: Duration) -> Result<()> {
        let target = self.ticks_of(to.as_secs_f64());
        // ffmpeg-next only exposes a format-level seek (default stream); for
        // an audio-only file that is this stream, for a video file it is the
        // video stream, whose GOP granularity is too coarse to start audio
        // decoding near `to`. Seek the audio stream itself, the way
        // `Input::seek` does, with the same EOF-latch clearing.
        // SAFETY: `input` owns a valid `AVFormatContext`; `stream_index` is
        // one of its streams; the integer bounds are the same ones
        // `Input::seek` passes for a backward seek.
        unsafe {
            let context = self.input.as_mut_ptr();
            let pb = (*context).pb;
            if !pb.is_null() && (*pb).error == ffmpeg::ffi::AVERROR_EXIT {
                (*pb).error = 0;
                (*pb).eof_reached = 0;
            }
            let status = ffmpeg::ffi::avformat_seek_file(
                context,
                libc::c_int::try_from(self.stream_index).unwrap_or(-1),
                i64::MIN,
                target,
                target,
                0,
            );
            if status < 0 {
                return Err(Error::Audio(format!("seek to {to:?}: {status}")));
            }
        }
        self.decoder.flush();
        self.flushed = false;
        self.cursor = to;
        self.preroll_pending = true;
        Ok(())
    }

    /// Next decoded span, resampled to `out_rate`, with its source start
    /// time. `None` at end of stream.
    ///
    /// The first frame with a real pts after an [`AudioStream::seek`] keeps
    /// its own start even when that is before the seek target: lossy
    /// codecs work in fixed frames (AAC 1024 samples = 64 ms at 16 kHz,
    /// mp3 1152) and the demuxer lands on the frame covering `from`, so
    /// callers trim that pre-roll against `from`. Every later chunk, and
    /// the resampler's flush output (which has no pts at all), is kept
    /// monotonic from the cursor.
    pub fn next_chunk(&mut self, out_rate: u32) -> Result<Option<AudioChunk>> {
        let mut chunk = match self.pull(out_rate)? {
            Some(chunk) => chunk,
            None => return Ok(None),
        };
        if chunk.has_pts && self.preroll_pending {
            self.preroll_pending = false;
        } else if chunk.start < self.cursor {
            chunk.start = self.cursor;
        }
        let frames = chunk.samples.len() / usize::from(self.channels).max(1);
        let span = Duration::try_from_secs_f64(frames as f64 / f64::from(chunk.rate))
            .unwrap_or(Duration::ZERO);
        self.cursor = chunk.start + span;
        Ok(Some(chunk))
    }

    /// The raw pull: packets → decoder → resampler, plus the end-of-stream
    /// flush of what the resampler still holds.
    fn pull(&mut self, out_rate: u32) -> Result<Option<AudioChunk>> {
        if !self.flushed {
            while let Some((stream, packet)) = self.input.packets().next() {
                if stream.index() != self.stream_index {
                    continue;
                }
                match self.decoder.send_packet(&packet) {
                    Ok(()) => {}
                    Err(error) if is_retryable(&error) => {}
                    Err(error) => return Err(Error::Audio(format!("send_packet: {error}"))),
                }
                if let Some(chunk) = self.drain(out_rate)? {
                    return Ok(Some(chunk));
                }
            }
            self.decoder
                .send_eof()
                .map_err(|error| Error::Audio(format!("send_eof: {error}")))?;
            self.flushed = true;
        }
        // Draining: whatever the resampler still holds comes out here.
        if let Some(chunk) = self.drain(out_rate)? {
            return Ok(Some(chunk));
        }
        if let Some(resampler) = self.resampler.as_mut() {
            let capacity = usize::try_from(u64::from(self.rate) * 2).unwrap_or(4096);
            let mut out = ffmpeg::frame::Audio::empty();
            // SAFETY: `alloc` reserves the frame's sample buffers for a
            // fixed format/count/layout; the resampler then writes at
            // most `capacity` f32 values into plane 0.
            unsafe {
                out.alloc(
                    ffmpeg::format::Sample::F32(SampleType::Packed),
                    capacity,
                    self.layout,
                );
            }
            match resampler.flush(&mut out) {
                Ok(_) => {}
                Err(error) if is_retryable(&error) => {}
                Err(error) => return Err(Error::Audio(format!("resampler flush: {error}"))),
            }
            if out.samples() > 0 {
                return Ok(Some(self.chunk_from(&out)));
            }
        }
        Ok(None)
    }

    /// Collects every decoded frame ready now, converts it to f32 at
    /// `out_rate` and returns it as one chunk (or `None` when the decoder
    /// needs more input).
    fn drain(&mut self, out_rate: u32) -> Result<Option<AudioChunk>> {
        let mut converted: Vec<f32> = Vec::new();
        let mut first_pts: Option<i64> = None;
        loop {
            let mut frame = ffmpeg::frame::Audio::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {}
                Err(error) if is_retryable(&error) => break,
                Err(error) => return Err(Error::Audio(format!("receive_frame: {error}"))),
            }
            if first_pts.is_none() {
                first_pts = frame.pts();
            }
            // PCM decoders leave the layout "unspecified"; swresample
            // compares layouts strictly, so both sides get the standard one
            // for the channel count (P0 lesson, spike B `pcm.rs`).
            frame.set_channel_layout(layout_for(frame.channels()));
            let in_format = frame.format();
            let in_rate = frame.rate();
            let key = (in_format, self.layout, in_rate, out_rate);
            if self.resampler.is_none() || self.resampler_key != Some(key) {
                self.resampler = Some(
                    ffmpeg::software::resampling::Context::get(
                        in_format,
                        self.layout,
                        in_rate,
                        ffmpeg::format::Sample::F32(SampleType::Packed),
                        self.layout,
                        out_rate,
                    )
                    .map_err(|error| Error::Audio(format!("creating resampler: {error}")))?,
                );
                self.resampler_key = Some(key);
            }
            // Output capacity must cover upsampling: swresample returns
            // EAGAIN when the caller-supplied output frame is too small.
            let needed = u64::from(frame.samples() as u32) * u64::from(out_rate)
                / u64::from(in_rate.max(1))
                + 16;
            let mut out = ffmpeg::frame::Audio::empty();
            // SAFETY: as above — room for the resampler's output of this
            // frame, covering upsampling, before `run` fills it.
            unsafe {
                out.alloc(
                    ffmpeg::format::Sample::F32(SampleType::Packed),
                    usize::try_from(needed).unwrap_or(usize::MAX / 2),
                    self.layout,
                );
            }
            let resampler = self.resampler.as_mut().expect("resampler just built");
            resampler
                .run(&frame, &mut out)
                .map_err(|error| Error::Audio(format!("swr_convert_frame: {error}")))?;
            // Packed f32 comes back as one plane of interleaved samples.
            let count = out.samples() * usize::from(out.channels());
            let bytes = out.data(0);
            // SAFETY: swresample wrote `count` f32 values (4 bytes each) to
            // this plane; AVFrame planes are aligned for any scalar type.
            let values = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<f32>(), count) };
            converted.extend_from_slice(values);
        }
        if converted.is_empty() {
            return Ok(None);
        }
        let start = self.secs_of_ticks(first_pts.unwrap_or(0));
        Ok(Some(AudioChunk {
            start,
            rate: out_rate,
            samples: converted,
            has_pts: first_pts.is_some(),
        }))
    }

    fn chunk_from(&self, frame: &ffmpeg::frame::Audio) -> AudioChunk {
        let count = frame.samples() * usize::from(frame.channels());
        let bytes = frame.data(0);
        // SAFETY: as in `drain` — the plane holds `count` interleaved f32.
        let values = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<f32>(), count) };
        AudioChunk {
            // No pts on flush output; `next_chunk` clamps this to the cursor.
            start: Duration::ZERO,
            rate: frame.rate(),
            samples: values.to_vec(),
            has_pts: false,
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
}

/// The standard layout for a channel count (FFmpeg's own default order).
/// PCM decoders report layouts loosely; both resampler sides get this exact
/// value so the comparison never fails on "unspecified".
fn layout_for(channels: u16) -> ChannelLayout {
    match channels {
        1 => ChannelLayout::MONO,
        2 => ChannelLayout::STEREO,
        _ => ChannelLayout::default(i32::from(channels)),
    }
}

/// Reads exact source-time windows of one audio clip for the mixer: keeps a
/// short tail of decoded samples so the render thread's sequential windows
/// never re-seek, and seeks when the window jumps.
///
/// Output is always exactly `(to − from)` worth of interleaved frames at
/// `rate`/`channels` (silence past the end of the file), converted to the
/// requested channel count.
pub(crate) struct WindowAudioReader {
    stream: AudioStream,
    rate: u32,
    channels: u16,
    /// Interleaved samples beginning at `buffered_start`.
    buffered: Vec<f32>,
    buffered_start: Option<Duration>,
}

impl WindowAudioReader {
    pub(crate) fn open(path: &Path, rate: u32, channels: u16) -> Result<WindowAudioReader> {
        let stream = AudioStream::open(path)?;
        Ok(WindowAudioReader {
            stream,
            rate,
            channels,
            buffered: Vec::new(),
            buffered_start: None,
        })
    }

    /// A window of the clip's audio, exactly `(to − from)` frames long at
    /// `self.rate`, interleaved with `self.channels` channels. Silence
    /// where the clip has no audio (before start, after end).
    pub(crate) fn read_window(&mut self, from: Duration, to: Duration) -> Vec<f32> {
        let channels = usize::from(self.channels);
        let want_frames = crate::mix::frames_between(from, to, self.rate).max(0) as usize;
        let want_samples = want_frames * channels;

        let covered_until = self.buffered_start.map_or(Duration::ZERO, |start| {
            start + frames_duration_of(self.buffered.len() / channels.max(1), self.rate)
        });
        let need_seek = match self.buffered_start {
            None => true,
            Some(start) => from < start || from >= covered_until,
        };
        if need_seek {
            self.buffered.clear();
            self.buffered_start = None;
            if self.stream.seek(from).is_ok() {
                while let Ok(Some(chunk)) = self.stream.next_chunk(self.rate) {
                    if self.buffered_start.is_none() {
                        // The first chunk may begin before `from`; record
                        // its real start so the slice below trims it off.
                        self.buffered_start = Some(chunk.start);
                    }
                    let source_channels = usize::from(self.stream.channels);
                    let converted = convert_channels(&chunk.samples, source_channels, channels);
                    self.buffered.extend_from_slice(&converted);
                    if buffered_covers(
                        self.buffered_start,
                        self.buffered.len() / channels.max(1),
                        self.rate,
                        to,
                    ) {
                        break;
                    }
                }
            }
        } else {
            while let Ok(Some(chunk)) = self.stream.next_chunk(self.rate) {
                if self.buffered_start.is_none() {
                    // Continuing the buffer: the new chunk starts where
                    // the buffered samples end.
                    self.buffered_start = Some(covered_until);
                }
                let source_channels = usize::from(self.stream.channels);
                let converted = convert_channels(&chunk.samples, source_channels, channels);
                self.buffered.extend_from_slice(&converted);
                if buffered_covers(
                    self.buffered_start,
                    self.buffered.len() / channels.max(1),
                    self.rate,
                    to,
                ) {
                    break;
                }
            }
        }

        // Slice [from, to) exactly, padding silence past the end of file.
        let mut out = vec![0.0_f32; want_samples];
        if let Some(start) = self.buffered_start {
            let skip_frames = crate::mix::frames_between(start, from, self.rate).max(0) as usize;
            let skip_samples = (skip_frames * channels).min(self.buffered.len());
            let available = self.buffered.len() - skip_samples;
            let copy = want_samples.min(available);
            out[..copy].copy_from_slice(&self.buffered[skip_samples..skip_samples + copy]);
            // The next window starts at `to`; drop everything before it.
            let keep_from = skip_samples + copy;
            self.buffered.drain(..keep_from);
            self.buffered_start = Some(to);
        }
        out
    }
}

fn buffered_covers(start: Option<Duration>, frames: usize, rate: u32, until: Duration) -> bool {
    match start {
        None => false,
        Some(start) => start + frames_duration_of(frames, rate) >= until,
    }
}

fn frames_duration_of(frames: usize, rate: u32) -> Duration {
    let micros = frames as u64 * 1_000_000 / u64::from(rate.max(1));
    Duration::from_micros(micros)
}

/// Adapts decoded samples to the mixer's channel count: any width is mixed
/// down to the average channel and spread across the target channels.
/// 1↔2 is the realistic case; wider layouts take the best-effort path.
fn convert_channels(samples: &[f32], from: usize, to: usize) -> Vec<f32> {
    if from == to || from == 0 || to == 0 {
        return samples.to_vec();
    }
    let frames = samples.len() / from;
    let mut out = Vec::with_capacity(frames * to);
    for frame in 0..frames {
        let begin = frame * from;
        let end = begin + from;
        let sum: f32 = samples[begin..end].iter().sum();
        let average = sum / from as f32;
        for _ in 0..to {
            out.push(average);
        }
    }
    out
}

/// Streams one clip's decoded PCM in playback order, a bounded amount at a
/// time: the export mixer's reader for sources whose mid-stream seeks are
/// not sample-exact (AAC, MP3, FLAC, …) and for clips processed over several
/// passes (voice isolation).
///
/// It opens the source once, seeks to the clip's start and decodes forward,
/// so the samples are exactly the ones `decode_audio_stereo` produces over
/// the clip's whole source span, followed by the clip alignment: trimmed to
/// `source_start`, zero-padded when the source's first sample starts late,
/// and zero-padded to exactly [`frames`](ClipAudioReader::frames) stereo
/// frames. Output is interleaved stereo f32 at `sample_rate` (48 kHz in the
/// exporter). Memory is one decoder chunk plus the samples not yet returned,
/// whatever the clip's length (issue 21).
pub struct ClipAudioReader {
    stream: AudioStream,
    source_channels: usize,
    from: Duration,
    to: Duration,
    rate: u32,
    frames: usize,
    /// Where the first contributed sample of the source really sits (the
    /// `Pcm::start` of a whole decode), or `from` once the stream ends
    /// without contributing anything.
    started: Option<Duration>,
    /// Alignment shift in output frames, decided once `started` is known:
    /// positive pads leading zeros, negative drops decoded frames.
    shift: Option<i64>,
    leading_zeros: usize,
    skip_raw: usize,
    /// Converted stereo samples not yet emitted and the read cursor into it.
    pending: Vec<f32>,
    pending_pos: usize,
    emitted: usize,
    done: bool,
}

impl ClipAudioReader {
    /// Opens `path` for the clip that spans `source_span` source seconds
    /// from `source_start`, as stereo at `sample_rate` (the same span and
    /// alignment the exporter's whole-clip decode uses).
    pub fn open(
        path: &Path,
        source_start: f64,
        source_span: f64,
        sample_rate: u32,
    ) -> Result<ClipAudioReader> {
        if sample_rate == 0 {
            return Err(Error::Audio("sample_rate must be > 0".to_owned()));
        }
        let start = source_start.max(0.0);
        let span = source_span.max(0.0);
        let from = Duration::from_secs_f64(start);
        let to = Duration::from_secs_f64((start + span).max(0.0));
        let frames = (span * f64::from(sample_rate)).round() as usize;
        let mut stream = AudioStream::open(path)?;
        let source_channels = usize::from(stream.channels);
        stream.seek(from)?;
        Ok(ClipAudioReader {
            stream,
            source_channels,
            from,
            to,
            rate: sample_rate,
            frames,
            started: None,
            shift: None,
            leading_zeros: 0,
            skip_raw: 0,
            pending: Vec::new(),
            pending_pos: 0,
            emitted: 0,
            done: false,
        })
    }

    /// The clip's PCM length in stereo frames at the reader's sample rate.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The next chunk of aligned clip frames (interleaved stereo at the
    /// reader's sample rate), at most `max_frames` frames; `None` once all
    /// [`frames`](ClipAudioReader::frames) have been returned.
    pub fn next_chunk(&mut self, max_frames: usize) -> Result<Option<Vec<f32>>> {
        if max_frames == 0 || self.emitted >= self.frames {
            return Ok(None);
        }
        let mut out: Vec<f32> = Vec::new();
        loop {
            self.settle_shift()?;
            if out.len() / 2 >= max_frames || self.emitted >= self.frames {
                break;
            }
            let room = (max_frames - out.len() / 2).min(self.frames - self.emitted);
            if self.leading_zeros > 0 {
                let take = self.leading_zeros.min(room);
                out.extend(std::iter::repeat_n(0.0_f32, take * 2));
                self.leading_zeros -= take;
                self.emitted += take;
                continue;
            }
            if self.skip_raw > 0 {
                let available = self.pending_frames();
                if available == 0 {
                    if self.done {
                        self.skip_raw = 0;
                    } else {
                        self.decode_more()?;
                    }
                    continue;
                }
                let take = self.skip_raw.min(available);
                self.pending_pos += take * 2;
                self.skip_raw -= take;
                self.compact_pending();
                continue;
            }
            let available = self.pending_frames();
            if available > 0 {
                let take = available.min(room);
                let start = self.pending_pos;
                out.extend_from_slice(&self.pending[start..start + take * 2]);
                self.pending_pos += take * 2;
                self.emitted += take;
                self.compact_pending();
                continue;
            }
            if self.done {
                // Past the source's end: silence to the clip's frame count.
                out.extend(std::iter::repeat_n(0.0_f32, room * 2));
                self.emitted += room;
                continue;
            }
            self.decode_more()?;
        }
        if out.is_empty() {
            Ok(None)
        } else {
            Ok(Some(out))
        }
    }

    /// True once every clip frame has been returned.
    pub fn is_finished(&self) -> bool {
        self.emitted >= self.frames
    }

    fn pending_frames(&self) -> usize {
        (self.pending.len() - self.pending_pos) / 2
    }

    fn compact_pending(&mut self) {
        if self.pending_pos > 0
            && (self.pending_pos >= self.pending.len() || self.pending_pos >= 8192)
        {
            self.pending.drain(..self.pending_pos);
            self.pending_pos = 0;
        }
    }

    /// Computes the alignment shift once the first contributing sample's
    /// time is known (or the stream ended without any): the whole-clip
    /// decode's `align_and_trim` step.
    fn settle_shift(&mut self) -> Result<()> {
        while self.shift.is_none() && self.started.is_none() && !self.done {
            self.decode_more()?;
        }
        if self.shift.is_none() {
            let started = self.started.unwrap_or(self.from);
            let delta = started.as_secs_f64() - self.from.as_secs_f64();
            let shift = (delta * f64::from(self.rate)).round() as i64;
            self.shift = Some(shift);
            if shift > 0 {
                self.leading_zeros = shift as usize;
            } else if shift < 0 {
                self.skip_raw = (-shift) as usize;
            }
        }
        Ok(())
    }

    /// Pulls one more decoded chunk and appends what it contributes to the
    /// clip's span — the same trimming (`keep_within`) and channel
    /// conversion as the whole-clip decode.
    fn decode_more(&mut self) -> Result<()> {
        if self.done {
            return Ok(());
        }
        let Some(chunk) = self.stream.next_chunk(self.rate)? else {
            self.done = true;
            return Ok(());
        };
        if chunk.start >= self.to {
            self.done = true;
            return Ok(());
        }
        let (kept, first) = keep_within(&chunk, self.from, self.to, self.source_channels);
        if !kept.is_empty() && self.started.is_none() {
            self.started = Some(first);
        }
        if !kept.is_empty() {
            let converted = convert_channels(&kept, self.source_channels, 2);
            self.pending.extend_from_slice(&converted);
        }
        let frames = chunk.samples.len() / self.source_channels.max(1);
        let chunk_end = chunk.start
            + Duration::try_from_secs_f64(frames as f64 / f64::from(chunk.rate))
                .unwrap_or(Duration::ZERO);
        if chunk_end >= self.to {
            self.done = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    pub(super) fn ffmpeg_bin() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("FFMPEG_BIN") {
            let path = PathBuf::from(path);
            if path.is_file() {
                return Some(path);
            }
        }
        for candidate in ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"] {
            let path = PathBuf::from(candidate);
            if path.is_file() {
                return Some(path);
            }
        }
        let output = Command::new("which").arg("ffmpeg").output().ok()?;
        if !output.status.success() {
            return None;
        }
        let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        path.is_file().then_some(path)
    }

    /// A 4 s 16 kHz mono AAC file (1024-sample frames = 64 ms; 1.5 s is
    /// 23.4 frames in, so a window starting there begins inside a frame).
    fn aac_clip() -> Option<PathBuf> {
        let ffmpeg = ffmpeg_bin()?;
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR"))?;
        let dir = PathBuf::from(base).join("editroom-media-tests");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("reader-aac-4s.m4a");
        if path.is_file() {
            return Some(path);
        }
        let temp = dir.join(format!("reader-aac-{}.m4a", std::process::id()));
        let status = Command::new(ffmpeg)
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anoisesrc=d=4:r=16000:c=pink:a=0.3:s=11",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-ac",
                "1",
                "-ar",
                "16000",
            ])
            .arg(&temp)
            .status()
            .ok()?;
        if !status.success() {
            let _ = std::fs::remove_file(&temp);
            return None;
        }
        match std::fs::rename(&temp, &path) {
            Ok(()) => Some(path),
            Err(_) => {
                let _ = std::fs::remove_file(&temp);
                path.is_file().then_some(path)
            }
        }
    }

    /// A chunk that starts before `from` (the codec frame covering a seek
    /// target) has its pre-roll dropped, not bucketed as if it began at
    /// `from`: 1 kHz samples, 10 ms buckets, the chunk begins 32 ms early.
    #[test]
    fn buckets_drop_samples_before_from() {
        let from = Duration::from_millis(500);
        let to = Duration::from_millis(600);
        let mut samples = vec![9.0_f32; 32]; // pre-roll, must not be counted
        samples.extend(std::iter::repeat_n(0.5_f32, 40)); // 40 ms after `from`
        let chunk = AudioChunk {
            start: Duration::from_millis(468),
            rate: 1000,
            samples,
            has_pts: true,
        };
        let mut buckets = Buckets::new(100);
        buckets.push_chunk(&chunk, from, to);
        // 40 ms of kept samples → four 10 ms buckets, all from the 0.5 part.
        assert_eq!(buckets.max.len(), 4);
        assert!(
            buckets.max.iter().all(|value| *value == 0.5),
            "pre-roll leaked into buckets: {:?}",
            buckets.max
        );
        let waveform = buckets.finish().expect("finish");
        assert!(waveform.rms.iter().all(|rms| (rms - 0.5).abs() < 1e-6));
    }

    /// `WindowAudioReader` seeks to an AAC frame boundary and must trim the
    /// pre-roll of the frame covering `from` before slicing the window: a
    /// window starting at 1.5 s (inside a frame) has to match the whole-file
    /// decode at 1.5 s, not at 1.5 s minus the 512 pre-roll samples.
    #[test]
    fn clip_audio_reader_trims_the_aac_pre_roll_after_a_seek() {
        let Some(path) = aac_clip() else {
            return;
        };
        let rate = 16_000u32;
        let whole = decode_audio(&path, Duration::ZERO, Duration::from_secs(4), rate)
            .expect("whole decode");
        let mut reader = WindowAudioReader::open(&path, rate, 1).expect("open reader");
        // Sequential read first (buffers the tail), then a jump to 1.5 s.
        let first = reader.read_window(Duration::ZERO, Duration::from_millis(500));
        assert_eq!(first.len(), 8_000);
        let from = Duration::from_millis(1_500);
        let to = Duration::from_millis(3_500);
        let window = reader.read_window(from, to);
        assert_eq!(window.len(), 2 * 16_000);
        // Skip the restarted decoder's first AAC frame (64 ms): afterwards
        // the window equals the whole decode at the same source time.
        let skip = 1024usize;
        let base = 24_000usize; // 1.5 s at 16 kHz
        let mut best = (0isize, f32::INFINITY);
        for lag in -600isize..=600 {
            let mut sum = 0.0_f64;
            let mut count = 0usize;
            for (i, value) in window.iter().enumerate().skip(skip).take(4096) {
                let at = base as isize + i as isize + lag;
                if at < 0 || at as usize >= whole.samples.len() {
                    continue;
                }
                sum += f64::from((*value - whole.samples[at as usize]).abs());
                count += 1;
            }
            let error = (sum / count.max(1) as f64) as f32;
            if error < best.1 {
                best = (lag, error);
            }
        }
        assert!(
            best.0.abs() <= 1,
            "WindowAudioReader window is shifted by {} samples (mean error {:.5})",
            best.0,
            best.1
        );
        assert!(best.1 < 0.01, "mean error {:.5}", best.1);
    }
}

#[cfg(test)]
mod stereo_tests {
    use super::*;
    use std::io::Write;

    /// `convert_channels`: mono becomes both channels, stereo passes through,
    /// and wider layouts are averaged across the target.
    #[test]
    fn convert_channels_spreads_mono_and_keeps_stereo() {
        assert_eq!(
            convert_channels(&[0.25, -0.5], 1, 2),
            vec![0.25, 0.25, -0.5, -0.5]
        );
        assert_eq!(
            convert_channels(&[0.1, 0.2, 0.3, 0.4], 2, 2),
            vec![0.1, 0.2, 0.3, 0.4]
        );
        // 4-channel frame averaged into both stereo channels.
        let quad = convert_channels(&[0.1, 0.2, 0.3, 0.4], 4, 2);
        assert_eq!(quad, vec![0.25, 0.25]);
        assert_eq!(convert_channels(&[], 2, 2), Vec::<f32>::new());
    }

    /// Writes a tiny PCM16 WAV file by hand (no extra dependency).
    pub(super) fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut file = std::fs::File::create(path).expect("create wav");
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        file.write_all(&channels.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        let byte_rate = rate * u32::from(channels) * 2;
        file.write_all(&byte_rate.to_le_bytes()).unwrap();
        file.write_all(&(channels * 2).to_le_bytes()).unwrap();
        file.write_all(&16u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_len.to_le_bytes()).unwrap();
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
    }

    #[test]
    fn decode_audio_stereo_centres_mono_and_resamples_to_48k() {
        let base = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let dir = std::path::PathBuf::from(base).join("editroom-media-tests");
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join(format!("mono-{}.wav", std::process::id()));
        // 0.25 s of a 1 kHz sine at amplitude 0.5, 24 kHz mono (so the
        // resampler is exercised too).
        let rate = 24_000u32;
        let frames = rate as usize / 4;
        let samples: Vec<i16> = (0..frames)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                ((2.0 * std::f64::consts::PI * 1000.0 * t).sin() * 0.5 * 32767.0) as i16
            })
            .collect();
        write_wav(&path, rate, 1, &samples);
        let pcm = decode_audio_stereo(&path, Duration::ZERO, Duration::from_millis(250), 48_000)
            .expect("decode_audio_stereo succeeds");
        assert_eq!(pcm.sample_rate, 48_000);
        assert_eq!(pcm.channels, 2);
        // 0.25 s at 48 kHz is 12 000 frames; the resampler's tail can be a
        // few dozen frames short (callers pad with silence), never long.
        let frames = pcm.samples.len() / 2;
        assert!(
            (11_900..=12_000).contains(&frames),
            "decoded {frames} frames for 0.25 s"
        );
        assert_eq!(
            pcm.samples[0], pcm.samples[1],
            "mono lands in both channels"
        );
        let middle = 6_000 * 2;
        assert!((pcm.samples[middle] - pcm.samples[middle + 1]).abs() < 1e-6);
        let peak = pcm.samples.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!((peak - 0.5).abs() < 0.02, "peak {peak}");
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod stream_reader_tests {
    use super::reader_tests::ffmpeg_bin;
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    fn test_dir() -> Option<PathBuf> {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR"))?;
        let dir = PathBuf::from(base).join("editroom-media-tests");
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// The exporter's pre-streaming reference: the whole clip decoded at
    /// once (`decode_audio_stereo`) and aligned/trimmed to `want_frames`.
    fn whole_clip_reference(path: &Path, start: f64, span: f64, rate: u32) -> Vec<f32> {
        let from = Duration::from_secs_f64(start.max(0.0));
        let to = Duration::from_secs_f64((start.max(0.0) + span.max(0.0)).max(0.0));
        let want_frames = (span.max(0.0) * f64::from(rate)).round() as usize;
        let pcm = decode_audio_stereo(path, from, to, rate).expect("whole decode");
        let mut samples = pcm.samples;
        let delta = pcm.start.as_secs_f64() - from.as_secs_f64();
        let shift = (delta * f64::from(rate)).round() as i64;
        if shift > 0 {
            let mut padded = vec![0.0_f32; shift as usize * 2];
            padded.extend_from_slice(&samples);
            samples = padded;
        } else if shift < 0 {
            let skip = ((-shift) as usize * 2).min(samples.len());
            samples.drain(..skip);
        }
        samples.resize(want_frames * 2, 0.0);
        samples
    }

    fn stream_clip(path: &Path, start: f64, span: f64, rate: u32, max_frames: usize) -> Vec<f32> {
        let mut reader = ClipAudioReader::open(path, start, span, rate).expect("open reader");
        let mut out = Vec::new();
        while let Some(chunk) = reader.next_chunk(max_frames).expect("next chunk") {
            assert!(chunk.len() / 2 <= max_frames, "chunk over max_frames");
            out.extend_from_slice(&chunk);
        }
        assert_eq!(out.len(), reader.frames() * 2, "reader length");
        out
    }

    fn assert_matches_whole(label: &str, path: &Path) {
        let cases: [(f64, f64); 5] = [
            (0.0, 3.0),
            (0.3, 1.7),
            (1.0, 0.5),
            (0.0, 2.0),
            (2.6, 1.5), // past the end: zero padded tail
        ];
        for (start, span) in cases {
            let reference = whole_clip_reference(path, start, span, 48_000);
            for max_frames in [1, 4096, 7_777, 1_000_000] {
                let streamed = stream_clip(path, start, span, 48_000, max_frames);
                assert_eq!(
                    streamed.len(),
                    reference.len(),
                    "{label} start={start} span={span} max={max_frames}: length"
                );
                let first = streamed
                    .iter()
                    .zip(&reference)
                    .position(|(a, b)| a.to_bits() != b.to_bits());
                assert!(
                    first.is_none(),
                    "{label} start={start} span={span} max={max_frames}: sample {first:?} differs ({:?} vs {:?})",
                    first.map(|i| streamed[i]),
                    first.map(|i| reference[i])
                );
            }
        }
    }

    fn make_compressed(ffmpeg: &Path, dir: &Path, name: &str, args: &[&str]) -> Option<PathBuf> {
        let path = dir.join(name);
        let mut command = Command::new(ffmpeg);
        command
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg("anoisesrc=d=3:r=44100:c=pink:a=0.2:s=7")
            .args(args)
            .arg(&path);
        let status = command.status().ok()?;
        if !status.success() {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        Some(path)
    }

    /// The streaming clip reader yields the same bits as the whole-clip
    /// decode + alignment for PCM (44.1 kHz, 48 kHz, 8 kHz) and for the
    /// compressed codecs the exporter used to decode whole (AAC, MP3, FLAC),
    /// across chunk sizes and clips that start mid-stream or end past the
    /// file (issue 21).
    #[test]
    fn clip_audio_reader_matches_the_whole_clip_decode_for_pcm_and_compressed() {
        let Some(dir) = test_dir() else {
            eprintln!("skipping: no CARGO_TARGET_DIR/CARGO_TARGET_TMPDIR");
            return;
        };
        let tag = format!("{}-{}", std::process::id(), std::process::id());
        // PCM WAVs at three source rates (stereo 44.1 kHz, stereo 48 kHz,
        // mono 8 kHz) -> resampling + channel spread + non-grid starts.
        for (rate, channels) in [(44_100u32, 2u16), (48_000, 2), (8_000, 1)] {
            let path = dir.join(format!("stream-wav-{rate}-{tag}.wav"));
            let frames = (rate as usize) * 3;
            let mut samples = Vec::with_capacity(frames * usize::from(channels));
            for frame in 0..frames {
                let t = frame as f64 / f64::from(rate);
                let value = (2.0 * std::f64::consts::PI * 440.0 * t).sin() * 0.4;
                for ch in 0..usize::from(channels) {
                    let with_ch = value + 0.05 * ch as f64;
                    samples.push((with_ch * 32767.0) as i16);
                }
            }
            super::stereo_tests::write_wav(&path, rate, channels, &samples);
            assert_matches_whole(&format!("wav-{rate}"), &path);
            let _ = std::fs::remove_file(&path);
        }

        let Some(ffmpeg) = ffmpeg_bin() else {
            eprintln!("skipping the compressed clip reader checks: no ffmpeg");
            return;
        };
        let fixtures: [(&str, &[&str]); 4] = [
            (
                "stream-aac.m4a",
                &["-c:a", "aac", "-b:a", "128k", "-ar", "44100"],
            ),
            (
                "stream-mp3.mp3",
                &["-c:a", "libmp3lame", "-b:a", "128k", "-ar", "44100"],
            ),
            ("stream-flac.flac", &["-c:a", "flac", "-ar", "44100"]),
            (
                "stream-aac48.m4a",
                &["-c:a", "aac", "-b:a", "128k", "-ar", "48000"],
            ),
        ];
        let mut compared = 0;
        for (name, args) in fixtures {
            let Some(path) = make_compressed(&ffmpeg, &dir, name, args) else {
                eprintln!("skipping {name}: this ffmpeg cannot encode it");
                continue;
            };
            assert_matches_whole(name, &path);
            let _ = std::fs::remove_file(&path);
            compared += 1;
        }
        assert!(compared > 0, "no compressed fixture could be generated");
    }
}
