//! Command line of spike B.

use std::path::PathBuf;

use anyhow::{Context as _, bail};

/// How frames get produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// One frame per display refresh, the way the editor will play.
    Live,
    /// One frame per timer tick, each rendered with `Window::render_to_image`.
    /// The only mode that works while the session is locked.
    Timer,
}

impl Mode {
    fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "live" => Ok(Self::Live),
            "timer" => Ok(Self::Timer),
            _ => bail!("unknown mode {value:?} (live | timer)"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Timer => "timer",
        }
    }
}

const USAGE: &str = "\
spike-b-audio -- cpal playback with a GPUI playhead; A/V sync error over N seconds

USAGE:
  spike-b-audio --input <wav|m4a|aac> [OPTIONS]

OPTIONS:
  --input <PATH>      audio to play (WAV, or AAC made from a WAV)
  --reference <PATH>  the WAV a lossy --input was encoded from; the decode
                      offset of the two is then measured
  --mode <m>          live   one frame per display refresh (default)
                      timer one frame per timer tick, rendered offscreen; works
                            while the session is locked
  --seconds <S>       measured window after warm-up (default 60)
  --warmup <S>        seconds ignored before measuring starts (default 3)
  --interval-ms <S>   timer mode frame period (default 16.6667 = 60 Hz)
  --lead-ms <S>       live mode: how far ahead of the clock the playhead is drawn
                      (default: half the median frame interval measured while
                      running — the middle of the frame's time on screen;
                      4.167 ms until enough frames are seen)
  --buffer <N>        audio frames per callback asked from cpal (default 256, 0 = device default)
  --gain <0..1>       beep amplitude (default 0.02, quiet; 0.25 to listen)
  --png <PATH>        save one rendered frame as PNG (timer mode)
  --json              also print one RESULT_JSON line for scripts
  --label <TEXT>      name written into the result row
  -h, --help          this text
";

#[derive(Clone, Debug)]
pub struct Args {
    pub input: PathBuf,
    pub reference: Option<PathBuf>,
    pub mode: Mode,
    pub seconds: f64,
    pub warmup: f64,
    pub interval_ms: f64,
    pub lead_ms: Option<f64>,
    pub buffer_frames: u32,
    pub gain: f32,
    pub png: Option<PathBuf>,
    pub json: bool,
    pub label: String,
}

impl Args {
    pub fn parse<I: IntoIterator<Item = String>>(argv: I) -> anyhow::Result<Self> {
        let mut args = Self {
            input: PathBuf::new(),
            reference: None,
            mode: Mode::Live,
            seconds: 60.0,
            warmup: 3.0,
            interval_ms: 1000.0 / 60.0,
            lead_ms: None,
            buffer_frames: 256,
            gain: 0.02,
            png: None,
            json: false,
            label: String::new(),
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
                "--input" => args.input = PathBuf::from(value("--input")?),
                "--reference" => args.reference = Some(PathBuf::from(value("--reference")?)),
                "--mode" => args.mode = Mode::parse(&value("--mode")?)?,
                "--seconds" => args.seconds = value("--seconds")?.parse()?,
                "--warmup" => args.warmup = value("--warmup")?.parse()?,
                "--interval-ms" => args.interval_ms = value("--interval-ms")?.parse()?,
                "--lead-ms" => args.lead_ms = Some(value("--lead-ms")?.parse()?),
                "--buffer" => args.buffer_frames = value("--buffer")?.parse()?,
                "--gain" => args.gain = value("--gain")?.parse()?,
                "--png" => args.png = Some(PathBuf::from(value("--png")?)),
                "--json" => args.json = true,
                "--label" => args.label = value("--label")?,
                other => bail!("unknown argument {other:?}\n\n{USAGE}"),
            }
        }
        if args.input.as_os_str().is_empty() {
            bail!("--input is required\n\n{USAGE}");
        }
        if !args.input.is_file() {
            bail!("input not found: {}", args.input.display());
        }
        if args.label.is_empty() {
            args.label = args
                .input
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "audio".to_string());
        }
        for (name, value) in [
            ("--seconds", args.seconds),
            ("--warmup", args.warmup),
            ("--interval-ms", args.interval_ms),
        ] {
            if !value.is_finite() || value <= 0.0 {
                bail!("{name} must be a positive number");
            }
        }
        if !(0.0..=1.0).contains(&args.gain) {
            bail!("--gain must be between 0 and 1");
        }
        if let Some(lead) = args.lead_ms
            && (!lead.is_finite() || lead < 0.0)
        {
            bail!("--lead-ms must be a non-negative number");
        }
        Ok(args)
    }

    /// Total wall time after which the run ends no matter what.
    pub fn hard_deadline(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.warmup + self.seconds + 30.0)
    }
}
