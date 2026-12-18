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
    let mut samples: Vec<f32> = Vec::new();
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

/// One decoded, resampled span of audio and where it sits in the source.
pub(crate) struct Chunk {
    pub(crate) start: Duration,
    pub(crate) rate: u32,
    pub(crate) samples: Vec<f32>,
}

/// Clips a chunk to `[from, to]`, returning the kept samples and the source
/// time of the first kept sample (sample-accurate: lossy seeks can start a
/// frame early, and the caller reports the truth via `Pcm::start`).
fn keep_within(
    chunk: &Chunk,
    from: Duration,
    to: Duration,
    channels: usize,
) -> (Vec<f32>, Duration) {
    let channels = channels.max(1);
    let rate = f64::from(chunk.rate);
    let window_end = to.saturating_sub(from).as_secs_f64();
    let mut first_time: Option<f64> = None;
    let mut kept: Vec<f32> = Vec::new();
    let offset = chunk.start.saturating_sub(from).as_secs_f64();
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

    fn push_chunk(&mut self, chunk: &Chunk, from: Duration, to: Duration) {
        let rate = f64::from(chunk.rate);
        let window_end = to.saturating_sub(from).as_secs_f64();
        // Samples before `from` are skipped; everything after is bucketed by
        // its offset from `from` (plain arithmetic: no per-sample Duration).
        let offset = chunk.start.saturating_sub(from).as_secs_f64();
        let pps = f64::from(self.peaks_per_second);
        for (i, value) in chunk.samples.iter().enumerate() {
            let t = offset + i as f64 / rate;
            if t >= window_end {
                break;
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
/// The player's mixer holds one per audible clip.
pub(crate) struct AudioStream {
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
}

impl AudioStream {
    pub(crate) fn open(path: &Path) -> Result<AudioStream> {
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
        })
    }

    /// Repositions the demuxer to the audio packet at or before `to` and
    /// resets the decoder. Sample-accurate placement happens on decode by
    /// trimming against packet timestamps.
    pub(crate) fn seek(&mut self, to: Duration) -> Result<()> {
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
        Ok(())
    }

    /// Next decoded span, resampled to `out_rate`, with its source start
    /// time. `None` at end of stream.
    pub(crate) fn next_chunk(&mut self, out_rate: u32) -> Result<Option<Chunk>> {
        let mut chunk = match self.pull(out_rate)? {
            Some(chunk) => chunk,
            None => return Ok(None),
        };
        // The resampler's flush output has no pts of its own; keep chunk
        // starts monotonic from the seek position instead.
        if chunk.start < self.cursor {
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
    fn pull(&mut self, out_rate: u32) -> Result<Option<Chunk>> {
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
    fn drain(&mut self, out_rate: u32) -> Result<Option<Chunk>> {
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
        Ok(Some(Chunk {
            start,
            rate: out_rate,
            samples: converted,
        }))
    }

    fn chunk_from(&self, frame: &ffmpeg::frame::Audio) -> Chunk {
        let count = frame.samples() * usize::from(frame.channels());
        let bytes = frame.data(0);
        // SAFETY: as in `drain` — the plane holds `count` interleaved f32.
        let values = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<f32>(), count) };
        Chunk {
            // No pts on flush output; `next_chunk` clamps this to the cursor.
            start: Duration::ZERO,
            rate: frame.rate(),
            samples: values.to_vec(),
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
pub(crate) struct ClipAudioReader {
    stream: AudioStream,
    rate: u32,
    channels: u16,
    /// Interleaved samples beginning at `buffered_start`.
    buffered: Vec<f32>,
    buffered_start: Option<Duration>,
}

impl ClipAudioReader {
    pub(crate) fn open(path: &Path, rate: u32, channels: u16) -> Result<ClipAudioReader> {
        let stream = AudioStream::open(path)?;
        Ok(ClipAudioReader {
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
    fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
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
