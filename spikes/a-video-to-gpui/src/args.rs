//! Command line of the spike. Hand-rolled on purpose: the spike stays small and
//! every knob below changes a number in the results table.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, bail};

/// Which decoder backend to ask FFmpeg for.
///
/// `Software` is the Phase 0 baseline. `VideoToolbox` installs a hardware
/// device context and a `get_format` callback that picks
/// `AV_PIX_FMT_VIDEOTOOLBOX`; the decoder then reads frames back into system
/// memory (NV12) before `sws_scale`. Whether the hardware backend really
/// engaged is reported and checked (`hw_engaged`): a silent fallback to
/// software must not produce numbers labelled as hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwAccel {
    Software,
    VideoToolbox,
}

impl HwAccel {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "software" | "sw" => Ok(Self::Software),
            "videotoolbox" | "vt" => Ok(Self::VideoToolbox),
            _ => bail!("unknown hwaccel {value:?} (software | videotoolbox)"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Software => "software",
            Self::VideoToolbox => "videotoolbox",
        }
    }
}

/// What the spike does for a living.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// FFmpeg decode + YUV->BGRA only, no window. Throughput ceiling of the media side.
    Decode,
    /// No window: seek to `--seeks` spread targets and time demux seek +
    /// flush + decode until the frame covering each target is decoded.
    Seek,
    /// No window: `--streams` independent decoders run concurrently. Checks
    /// the hardware session limit and the aggregate throughput/CPU/RSS.
    Multi,
    /// GPUI only: a fresh synthetic frame goes through `paint_image` every display refresh.
    Upload,
    /// Play the clip at its own frame rate, paced by the display refresh.
    Realtime,
    /// Show every decoded frame as soon as the display allows.
    Max,
    /// Draw and render every frame as fast as possible, without waiting for a
    /// display refresh. Works behind a locked session, where GPUI gets no
    /// refresh callbacks at all.
    Offscreen,
}

impl Mode {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "decode" => Ok(Self::Decode),
            "seek" => Ok(Self::Seek),
            "multi" => Ok(Self::Multi),
            "upload" => Ok(Self::Upload),
            "realtime" => Ok(Self::Realtime),
            "max" => Ok(Self::Max),
            "offscreen" => Ok(Self::Offscreen),
            _ => bail!(
                "unknown mode {value:?} (decode | seek | multi | offscreen | realtime | max | upload)"
            ),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Decode => "decode",
            Self::Seek => "seek",
            Self::Multi => "multi",
            Self::Upload => "upload",
            Self::Realtime => "realtime",
            Self::Max => "max",
            Self::Offscreen => "offscreen",
        }
    }

    pub fn needs_window(self) -> bool {
        !matches!(self, Self::Decode | Self::Seek | Self::Multi)
    }

    /// False when a clip is optional (synthetic frames are used without one).
    pub fn needs_input(self) -> bool {
        matches!(
            self,
            Self::Decode | Self::Seek | Self::Multi | Self::Realtime | Self::Max
        )
    }
}

pub const USAGE: &str = "\
spike-a-video -- FFmpeg decode (software or VideoToolbox) rendered frame by frame in a GPUI window

USAGE:
  spike-a-video --mode <decode|seek|multi|offscreen|realtime|max|upload> [OPTIONS]

MODES:
  decode     no window. Decode + YUV->BGRA throughput and CPU of the media side.
  seek       no window. Demux seek + flush + decode to the frame covering each
             of --seeks targets (default 20, spread over the clip, shuffled).
             Reports seek-call and seek-to-frame latency; with --hwaccel
             videotoolbox it checks the hardware decoder's seek behaviour.
  multi      no window. --streams independent decoders (default 4) decode the
             clip concurrently for the measured window: aggregate throughput,
             CPU, RSS and a hardware session limit probe.
  offscreen  a real GPUI window that is drawn and rendered (Metal) without
             waiting for a display refresh. With --input it shows decoded
             frames, without one a fresh synthetic frame. Unpaced it runs as
             fast as possible; with --pace-fps it emulates playback on a timer
             grid of that many ticks per second (see --pace-fps).
             Works while the session is locked.
  realtime   live window: play the clip at its own frame rate, paced by the display.
  max        live window: show every decoded frame as fast as the display allows.
  upload     live window: no decoding, a fresh synthetic frame goes through
             paint_image every display refresh.

  The live modes need an awake display and an unlocked session: GPUI pauses a
  window's refresh callbacks while the window is occluded, and the lock screen
  occludes every window.

OPTIONS:
  --input <PATH>    clip to decode (required for decode/realtime/max, optional for offscreen)
  --size <WxH>      synthetic frame size when there is no --input (default 1920x1080)
  --seconds <S>     measured window after warm-up (default 12)
  --warmup <S>      seconds ignored before measuring starts (default 2)
  --hwaccel <NAME>  software (default) or videotoolbox (FFmpeg's VideoToolbox
                    hwaccel; the run fails with exit code 3 if the hardware
                    backend does not really engage)
  --threads <N>     libavcodec frame threads, 0 = automatic (default 0;
                    ignored for videotoolbox, which requires 1)
  --seeks <N>       seek mode: number of seek targets (default 20)
  --streams <N>     multi mode: concurrent decoders (default 4)
  --queue <N>       decoded frames buffered between decoder and UI (default 4)
  --label <TEXT>    name written into the result row (default: file stem)
  --json            also print one RESULT_JSON line for scripts
  --pace-fps <F>    offscreen mode: emulate playback on a grid of F ticks per
                    second (e.g. 60). Each tick shows the frame whose timestamp
                    is due, like a refresh-driven player would; the decoder is
                    throttled by the frame queue. A tick repeats the previous
                    frame when the next one is not due yet. 0 = unpaced.
  --png <PATH>      offscreen mode: save one rendered frame as PNG
  -h, --help        this text
";

#[derive(Clone, Debug)]
pub struct Args {
    pub mode: Mode,
    pub input: Option<PathBuf>,
    pub size: (u32, u32),
    pub seconds: f64,
    pub warmup: f64,
    pub threads: usize,
    pub queue: usize,
    pub label: String,
    pub json: bool,
    /// Save one rendered frame (`offscreen` mode) as PNG.
    pub png: Option<PathBuf>,
    /// `offscreen` mode: emulate playback on a timer grid of `pace_fps` ticks
    /// per second (each tick shows the frame due at the tick's time). 0 = unpaced.
    pub pace_fps: f64,
    /// Decoder backend requested (`--hwaccel`).
    pub hwaccel: HwAccel,
    /// `seek` mode: number of seek targets.
    pub seeks: usize,
    /// `multi` mode: number of concurrent decoders.
    pub streams: usize,
}

impl Args {
    pub fn parse<I: IntoIterator<Item = String>>(argv: I) -> anyhow::Result<Self> {
        let mut args = Self {
            mode: Mode::Realtime,
            input: None,
            size: (1920, 1080),
            seconds: 12.0,
            warmup: 2.0,
            threads: 0,
            queue: 4,
            label: String::new(),
            json: false,
            png: None,
            pace_fps: 0.0,
            hwaccel: HwAccel::Software,
            seeks: 20,
            streams: 4,
        };
        let mut it = argv.into_iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| -> anyhow::Result<String> {
                it.next().with_context(|| format!("{name} needs a value"))
            };
            match arg.as_str() {
                "-h" | "--help" => {
                    print!("{USAGE}");
                    std::process::exit(0);
                }
                "--mode" => args.mode = Mode::parse(&value("--mode")?)?,
                "--input" => args.input = Some(PathBuf::from(value("--input")?)),
                "--size" => {
                    let v = value("--size")?;
                    let (w, h) = v
                        .split_once('x')
                        .with_context(|| format!("--size expects WxH, got {v:?}"))?;
                    args.size = (w.parse()?, h.parse()?);
                }
                "--seconds" => args.seconds = value("--seconds")?.parse()?,
                "--warmup" => args.warmup = value("--warmup")?.parse()?,
                "--hwaccel" => args.hwaccel = HwAccel::parse(&value("--hwaccel")?)?,
                "--seeks" => args.seeks = value("--seeks")?.parse()?,
                "--streams" => args.streams = value("--streams")?.parse()?,
                "--threads" => args.threads = value("--threads")?.parse()?,
                "--queue" => args.queue = value("--queue")?.parse()?,
                "--label" => args.label = value("--label")?,
                "--json" => args.json = true,
                "--png" => args.png = Some(PathBuf::from(value("--png")?)),
                "--pace-fps" => args.pace_fps = value("--pace-fps")?.parse()?,
                other => bail!("unknown argument {other:?}\n\n{USAGE}"),
            }
        }
        if args.mode.needs_input() && args.input.is_none() {
            bail!("--input is required for --mode {}", args.mode.name());
        }
        match &args.input {
            Some(input) => {
                if !input.is_file() {
                    bail!("input clip not found: {}", input.display());
                }
                if args.label.is_empty() {
                    args.label = input
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "clip".to_string());
                }
            }
            None if args.label.is_empty() => {
                args.label = format!("synthetic-{}", size_name(args.size));
            }
            None => {}
        }
        if !(args.seconds.is_finite() && args.seconds > 0.0) {
            bail!("--seconds must be a positive number");
        }
        if !(args.warmup.is_finite() && args.warmup >= 0.0) {
            bail!("--warmup must be zero or more");
        }
        if args.queue == 0 {
            bail!("--queue must be at least 1");
        }
        if !args.pace_fps.is_finite() || args.pace_fps < 0.0 {
            bail!("--pace-fps must be zero or more");
        }
        if args.pace_fps > 0.0 && args.mode != Mode::Offscreen {
            bail!("--pace-fps only applies to --mode offscreen");
        }
        if args.seeks == 0 {
            bail!("--seeks must be at least 1");
        }
        if args.streams == 0 {
            bail!("--streams must be at least 1");
        }
        Ok(args)
    }

    /// Total wall time after which the run ends no matter what.
    pub fn hard_deadline(&self) -> Duration {
        Duration::from_secs_f64(self.warmup + self.seconds + 30.0)
    }
}

/// `1920x1080` for (1920, 1080).
pub fn size_name(size: (u32, u32)) -> String {
    format!("{}x{}", size.0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_input() -> String {
        format!("{}/src/main.rs", env!("CARGO_MANIFEST_DIR"))
    }

    fn base(mode: &str) -> Vec<String> {
        vec![
            "--mode".into(),
            mode.into(),
            "--input".into(),
            sample_input(),
            "--seconds".into(),
            "1".into(),
            "--warmup".into(),
            "0".into(),
        ]
    }

    #[test]
    fn parses_hwaccel_and_the_headless_modes() {
        let mut argv = base("decode");
        argv.extend(["--hwaccel".into(), "videotoolbox".into()]);
        let decode = Args::parse(argv).unwrap();
        assert_eq!(decode.hwaccel, HwAccel::VideoToolbox);
        assert_eq!(decode.mode, Mode::Decode);

        let mut argv = base("multi");
        argv.extend(["--streams".into(), "2".into()]);
        let multi = Args::parse(argv).unwrap();
        assert_eq!(multi.mode, Mode::Multi);
        assert_eq!(multi.streams, 2);

        let mut argv = base("seek");
        argv.extend(["--seeks".into(), "7".into()]);
        let seek = Args::parse(argv).unwrap();
        assert_eq!(seek.mode, Mode::Seek);
        assert_eq!(seek.seeks, 7);
    }

    #[test]
    fn rejects_unknown_hwaccel_and_zero_counts() {
        let mut argv = base("decode");
        argv.extend(["--hwaccel".into(), "cuda".into()]);
        assert!(Args::parse(argv).is_err());

        let mut argv = base("seek");
        argv.extend(["--seeks".into(), "0".into()]);
        assert!(Args::parse(argv).is_err());

        let mut argv = base("multi");
        argv.extend(["--streams".into(), "0".into()]);
        assert!(Args::parse(argv).is_err());
    }

    #[test]
    fn new_modes_are_headless_and_need_input() {
        for mode in [Mode::Seek, Mode::Multi] {
            assert!(!mode.needs_window());
            assert!(mode.needs_input());
        }
    }
}
