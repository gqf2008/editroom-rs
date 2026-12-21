//! Command line of the timeline-canvas spike. Hand-rolled like spike A's:
//! every flag below changes a number in the results table.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::bail;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Real GPUI window drawn and rendered (`render_to_image`) without
    /// waiting for a display refresh; works behind a locked session.
    Offscreen,
    /// Live window driven by the display refresh; needs an unlocked session.
    Live,
}

impl Mode {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "offscreen" => Ok(Self::Offscreen),
            "live" => Ok(Self::Live),
            _ => bail!("unknown mode {value:?} (offscreen | live)"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Offscreen => "offscreen",
            Self::Live => "live",
        }
    }
}

/// How much of the timeline the canvas shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    /// The whole timeline fits the canvas (all clips intersect the view).
    Full,
    /// A `--visible-seconds` window follows the playhead; clips outside are
    /// culled, the normal editor zoom.
    Normal,
}

impl ViewMode {
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        match value {
            "full" => Ok(Self::Full),
            "normal" => Ok(Self::Normal),
            _ => bail!("unknown view {value:?} (full | normal)"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Normal => "normal",
        }
    }
}

pub const USAGE: &str = "\
spike-c-timeline -- GPUI timeline canvas frame time with 500 clips

USAGE:
  spike-c-timeline --mode <offscreen|live> [OPTIONS]

MODES:
  offscreen  draw + render a real GPUI window without waiting for display
             refreshes (works while the session is locked). With --pace-fps
             the timer emulates a 60 Hz refresh grid and the pixel read-back
             is skipped, like playback; without it frames run back to back
             including render_to_image (GPU render + read-back).
  live       live window driven by the display refresh (needs an unlocked
             session; exits 2 after 5 s without a refresh callback).

OPTIONS:
  --clips <N>             number of clips across the 6 tracks (default 500)
  --view <full|normal>    full = whole timeline in view; normal = a window
                          of --visible-seconds follows the playhead, clips
                          outside are culled (default normal)
  --visible-seconds <S>   normal view: visible span in seconds (default 60)
  --seconds <S>           measured window after warm-up (default 10)
  --warmup <S>            seconds ignored before measuring (default 2)
  --pace-fps <F>          offscreen: emulate playback on an F Hz grid
                          (e.g. 60). 0 = unpaced (default 0)
  --size <WxH>            canvas size in device pixels at the assumed 2x
                          scale (default 1440x820). The window opens at
                          W/2 x (H/2 + 52) points (720x462 pt here); the
                          canvas measures 1440x878 px at scale factor 2.
  --label <TEXT>          name written into the result row
  --json                  also print one RESULT_JSON line
  --png <PATH>            offscreen: save one rendered frame as PNG
  -h, --help              this text
";

#[derive(Clone, Debug)]
pub struct Args {
    pub mode: Mode,
    pub clips: usize,
    pub view: ViewMode,
    pub visible_seconds: f64,
    pub seconds: f64,
    pub warmup: f64,
    pub pace_fps: f64,
    pub size: (u32, u32),
    pub label: String,
    pub json: bool,
    pub png: Option<PathBuf>,
}

impl Args {
    pub fn parse<I: IntoIterator<Item = String>>(argv: I) -> anyhow::Result<Self> {
        let mut args = Self {
            mode: Mode::Offscreen,
            clips: 500,
            view: ViewMode::Normal,
            visible_seconds: 60.0,
            seconds: 10.0,
            warmup: 2.0,
            pace_fps: 0.0,
            size: (1440, 820),
            label: String::new(),
            json: false,
            png: None,
        };
        let mut it = argv.into_iter();
        while let Some(arg) = it.next() {
            let mut value = |name: &str| -> anyhow::Result<String> {
                it.next()
                    .ok_or_else(|| anyhow::anyhow!("{name} needs a value"))
            };
            match arg.as_str() {
                "-h" | "--help" => {
                    print!("{USAGE}");
                    std::process::exit(0);
                }
                "--mode" => args.mode = Mode::parse(&value("--mode")?)?,
                "--clips" => args.clips = value("--clips")?.parse()?,
                "--view" => args.view = ViewMode::parse(&value("--view")?)?,
                "--visible-seconds" => {
                    args.visible_seconds = value("--visible-seconds")?.parse()?
                }
                "--seconds" => args.seconds = value("--seconds")?.parse()?,
                "--warmup" => args.warmup = value("--warmup")?.parse()?,
                "--pace-fps" => args.pace_fps = value("--pace-fps")?.parse()?,
                "--size" => {
                    let v = value("--size")?;
                    let (w, h) = v
                        .split_once('x')
                        .ok_or_else(|| anyhow::anyhow!("--size expects WxH, got {v:?}"))?;
                    args.size = (w.parse()?, h.parse()?);
                }
                "--label" => args.label = value("--label")?,
                "--json" => args.json = true,
                "--png" => args.png = Some(PathBuf::from(value("--png")?)),
                other => bail!("unknown argument {other:?}\n\n{USAGE}"),
            }
        }
        if args.clips == 0 {
            bail!("--clips must be at least 1");
        }
        if !(args.seconds.is_finite() && args.seconds > 0.0) {
            bail!("--seconds must be a positive number");
        }
        if !(args.warmup.is_finite() && args.warmup >= 0.0) {
            bail!("--warmup must be zero or more");
        }
        if !(args.pace_fps.is_finite() && args.pace_fps >= 0.0) {
            bail!("--pace-fps must be zero or more");
        }
        if args.pace_fps > 0.0 && args.mode != Mode::Offscreen {
            bail!("--pace-fps only applies to --mode offscreen");
        }
        if !(args.visible_seconds.is_finite() && args.visible_seconds > 0.0) {
            bail!("--visible-seconds must be a positive number");
        }
        if args.size.0 < 320 || args.size.1 < 200 {
            bail!("--size must be at least 320x200");
        }
        if args.label.is_empty() {
            args.label = format!(
                "{}-{}-{}-{}clips",
                args.mode.name(),
                args.view.name(),
                if args.pace_fps > 0.0 {
                    format!("{}hz", args.pace_fps as u32)
                } else {
                    "unpaced".to_string()
                },
                args.clips
            );
        }
        Ok(args)
    }

    /// Total wall time at which the run is ended no matter what.
    pub fn hard_deadline(&self) -> Duration {
        Duration::from_secs_f64(self.warmup + self.seconds + 30.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_acceptance_shape() {
        let args = Args::parse(Vec::<String>::new()).unwrap();
        assert_eq!(args.mode, Mode::Offscreen);
        assert_eq!(args.clips, 500);
        assert_eq!(args.view, ViewMode::Normal);
        assert_eq!(args.visible_seconds, 60.0);
        assert_eq!(args.size, (1440, 820));
        assert_eq!(args.label, "offscreen-normal-unpaced-500clips");
    }

    #[test]
    fn rejects_bad_combinations() {
        let many = |argv: &[&str]| -> anyhow::Result<Args> {
            Args::parse(argv.iter().map(|s| s.to_string()))
        };
        assert!(many(&["--clips", "0"]).is_err());
        assert!(many(&["--mode", "live", "--pace-fps", "60"]).is_err());
        assert!(many(&["--size", "100x100"]).is_err());
        assert!(many(&["--view", "sideways"]).is_err());
        assert!(many(&["--seconds", "0"]).is_err());
    }

    #[test]
    fn parses_live_and_full_view() {
        let args = Args::parse(
            ["--mode", "live", "--view", "full", "--clips", "1000"]
                .iter()
                .map(|s| s.to_string()),
        )
        .unwrap();
        assert_eq!(args.mode, Mode::Live);
        assert_eq!(args.view, ViewMode::Full);
        assert_eq!(args.clips, 1000);
    }
}
