//! Decoding audio to plain interleaved f32 stereo with FFmpeg, and measuring
//! where a lossy decode starts relative to its source.

use std::path::Path;

use anyhow::Context as _;
use ffmpeg_next as ffmpeg;
use ffmpeg_next::channel_layout::ChannelLayout;
use ffmpeg_next::format::sample::Type as SampleType;

/// Interleaved f32 samples: `[left, right, left, right, ...]`.
pub struct Pcm {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels as usize
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    /// One sample, wrapping around at the end of the clip.
    pub fn at(&self, frame: u64, channel: usize) -> f32 {
        let channels = usize::from(self.channels);
        let index = (frame as usize % self.frames()) * channels + channel;
        self.samples[index]
    }

    /// Mono mix at a lower rate, for correlating two decodes.
    fn decimated_mono(&self, stride: usize, seconds: f64) -> Vec<f32> {
        let take = (seconds * f64::from(self.rate)) as usize;
        let channels = usize::from(self.channels);
        (0..take.min(self.frames()))
            .step_by(stride)
            .map(|frame| {
                (0..channels)
                    .map(|channel| self.samples[frame * channels + channel])
                    .sum::<f32>()
                    / channels as f32
            })
            .collect()
    }
}

/// Decodes any audio FFmpeg understands (WAV, AAC in .m4a or .adts, ...) to
/// f32 stereo at `rate`, through swresample.
pub fn decode(path: &Path, rate: u32) -> anyhow::Result<Pcm> {
    let mut input = ffmpeg::format::input(path).context("opening audio")?;
    let stream = input
        .streams()
        .best(ffmpeg::media::Type::Audio)
        .context("no audio stream")?;
    let stream_index = stream.index();
    let context = ffmpeg::codec::Context::from_parameters(stream.parameters())?;
    let mut decoder = context.decoder().audio()?;
    let mut resampler: Option<ffmpeg::software::resampling::Context> = None;
    let mut samples = Vec::new();
    let mut packets = 0u64;

    for (stream, packet) in input.packets() {
        if stream.index() != stream_index {
            continue;
        }
        packets += 1;
        decoder.send_packet(&packet).context("send_packet")?;
        decode_available(&mut decoder, &mut resampler, rate, &mut samples)?;
    }
    decoder.send_eof().context("send_eof")?;
    decode_available(&mut decoder, &mut resampler, rate, &mut samples)?;
    anyhow::ensure!(packets > 0, "no audio packets in {}", path.display());

    Ok(Pcm {
        rate,
        channels: 2,
        samples,
    })
}

/// Drains decoded frames and converts each one to f32 stereo at `rate`.
fn decode_available(
    decoder: &mut ffmpeg::decoder::Audio,
    resampler: &mut Option<ffmpeg::software::resampling::Context>,
    rate: u32,
    samples: &mut Vec<f32>,
) -> anyhow::Result<()> {
    loop {
        let mut frame = ffmpeg::frame::Audio::empty();
        match decoder.receive_frame(&mut frame) {
            Ok(()) => {}
            Err(error) if is_retryable(&error) => return Ok(()),
            Err(error) => return Err(error).context("receive_frame"),
        }
        // PCM decoders leave the layout "unspecified"; swresample compares
        // layouts strictly, so both sides get the standard one for the count.
        frame.set_channel_layout(layout_for(frame.channels(), frame.channel_layout()));
        if resampler.is_none() {
            *resampler = Some(
                ffmpeg::software::resampling::Context::get(
                    frame.format(),
                    frame.channel_layout(),
                    frame.rate(),
                    ffmpeg::format::Sample::F32(SampleType::Packed),
                    ChannelLayout::STEREO,
                    rate,
                )
                .context("creating the resampler")?,
            );
        }
        let mut out = ffmpeg::frame::Audio::empty();
        resampler
            .as_mut()
            .expect("resampler was just created")
            .run(&frame, &mut out)
            .context("swr_convert_frame")?;
        // Packed f32 stereo comes back as one plane of interleaved samples.
        let count = out.samples() * usize::from(out.channels());
        let bytes = out.data(0);
        // SAFETY: swresample wrote `count` f32 values (4 bytes each) to this
        // plane; AVFrame planes are aligned for any scalar type.
        let values = unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast::<f32>(), count) };
        samples.extend_from_slice(values);
    }
}

/// The usual layout for `channels`, or the stream's own for unusual counts.
fn layout_for(channels: u16, fallback: ChannelLayout) -> ChannelLayout {
    match channels {
        1 => ChannelLayout::MONO,
        2 => ChannelLayout::STEREO,
        _ => fallback,
    }
}

/// "More input needed" / "no more output" are not errors in the new API.
fn is_retryable(error: &ffmpeg::Error) -> bool {
    match error {
        ffmpeg::Error::Eof => true,
        // AVERROR(EAGAIN) arrives as the positive POSIX code (35 on macOS, 11 on Linux).
        ffmpeg::Error::Other { errno } => *errno == libc::EAGAIN,
        _ => false,
    }
}

/// Where `probe` starts relative to `reference`, in milliseconds.
///
/// `0.0` when both begin with the same sample. Positive: the probe's first
/// sample is that far *into* the reference (content was cut). Negative: the
/// probe has that much extra audio before the reference starts (encoder
/// priming that was not trimmed). Both must share the sample rate.
pub fn start_offset_ms(reference: &Pcm, probe: &Pcm) -> Option<f64> {
    if reference.rate != probe.rate || reference.rate == 0 {
        return None;
    }
    // ~8 kHz is plenty to place a beep burst and keeps the search cheap.
    let stride = usize::try_from(reference.rate / 8000).ok()?.max(1);
    let a = reference.decimated_mono(stride, 2.0);
    let b = probe.decimated_mono(stride, 2.0);
    let n = a.len().min(b.len());
    let rate = f64::from(reference.rate) / stride as f64;
    let max_lag = (0.1 * rate) as usize; // +-100 ms
    let (mut best_lag, mut best) = (0isize, f64::MIN);
    for lag in -(max_lag as isize)..=(max_lag as isize) {
        // b[k] is compared with a[k + lag].
        let (a_from, b_from, len) = if lag >= 0 {
            (lag as usize, 0, n - lag as usize)
        } else {
            (0, usize::try_from(-lag).ok()?, n + lag as usize)
        };
        let correlation: f64 = (0..len)
            .map(|k| (a[a_from + k] * b[b_from + k]) as f64)
            .sum();
        if correlation > best {
            best = correlation;
            best_lag = lag;
        }
    }
    Some(best_lag as f64 * 1000.0 / rate)
}
