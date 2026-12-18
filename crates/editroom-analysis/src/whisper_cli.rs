//! A transcript provider that drives an external whisper-compatible CLI.
//!
//! The original app transcribes with Apple's on-device `SpeechTranscriber`
//! (`Engine/Transcripts.swift`); that is Apple-only, so this crate defines
//! providers and ships one that shells out to the user's own whisper build:
//! whisper.cpp (`whisper-cli`, `main`, `whisper`), `whisper-ctranslate2`, or
//! the Python `whisper` CLI. Models are never bundled; the user points the
//! provider at a model file. With no binary or no model the provider reports
//! [`Provider::status`]`().available == false` with a reason and returns
//! `Unavailable`, never panics.
//!
//! Output is parsed from the provider's JSON (`-ojf`/`-oj` for whisper.cpp,
//! `words` for ctranslate2 / `--word_timestamps True` for openai-whisper),
//! falling back to SRT then VTT when only subtitles were written.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::cache::{create_private_dir, default_cache_dir, fnv1a64, unique_stamp};
use crate::config::{
    AnalysisConfig, SETTINGS_WHISPER_BIN, SETTINGS_WHISPER_ENABLED, SETTINGS_WHISPER_MODEL,
    disabled_reason,
};
use crate::error::{AnalysisError, Result};
use crate::provider::{Provider, ProviderStatus, TranscriptRequest};
use crate::tags::{
    CommandOutput, WHISPER_PLACEHOLDERS, contains_placeholder, executable_name,
    expand_placeholders, is_executable, path_dirs, run_command, run_command_status, tail_of,
};

pub use crate::config::WHISPER_ENV_VARS;
use crate::transcript::{
    Segment, Transcript, Word, is_cjk_char, join_words, normalize_transcript, parse_timestamp,
    round_time, split_words, word_units,
};

/// Which whisper-compatible CLI family a program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliFlavor {
    /// whisper.cpp (`whisper-cli`, `main`, or a built `whisper`).
    WhisperCpp,
    /// `whisper-ctranslate2`.
    CTranslate2,
    /// The Python `whisper` CLI (`--output_format json --word_timestamps True`).
    OpenAIWhisper,
}

impl CliFlavor {
    /// Short stable name used in status lines and versions.
    pub fn as_str(self) -> &'static str {
        match self {
            CliFlavor::WhisperCpp => "whisper-cpp",
            CliFlavor::CTranslate2 => "ctranslate2",
            CliFlavor::OpenAIWhisper => "openai-whisper",
        }
    }

    /// Parses [`CliFlavor::as_str`] back (for environment configuration).
    pub fn parse(text: &str) -> Option<CliFlavor> {
        match text.trim().to_lowercase().as_str() {
            "whisper-cpp" | "whisper.cpp" | "whispercpp" | "cpp" => Some(CliFlavor::WhisperCpp),
            "ctranslate2" | "whisper-ctranslate2" => Some(CliFlavor::CTranslate2),
            "openai" | "openai-whisper" | "python-whisper" => Some(CliFlavor::OpenAIWhisper),
            _ => None,
        }
    }
}

/// Configuration of a [`WhisperCli`] provider.
#[derive(Debug, Clone, PartialEq)]
pub struct WhisperCliConfig {
    /// The CLI program; `None` searches `PATH` for a known name.
    pub program: Option<PathBuf>,
    /// The model file; `None` makes the provider unavailable with a reason.
    pub model: Option<PathBuf>,
    /// The CLI family; `None` is detected from `--help` and the file name.
    pub flavor: Option<CliFlavor>,
    /// Argument template overriding the flavour's preset. Placeholders:
    /// `{input}`, `{model}`, `{language}`, `{output_dir}`, `{output_base}`
    /// (`output_dir` + input stem, for whisper.cpp's `-of`). A `{language}`
    /// token (and a `-l`/`--language` flag right before it) is dropped when
    /// no language is set for flavours that auto-detect.
    ///
    /// `analysis.whisperArgs` holds extra arguments: a list without any
    /// placeholder is **appended after** the flavour's preset, while a list
    /// containing a placeholder is a full template that replaces the preset.
    pub args: Option<Vec<String>>,
    /// Language code; `None` lets whisper.cpp auto-detect (`-l auto`) and
    /// omits the flag for the other flavours.
    pub language: Option<String>,
    /// How long one transcription may run before the process is killed.
    pub timeout: Duration,
    /// Ask for word-level timestamps (default on).
    pub word_timestamps: bool,
}

impl Default for WhisperCliConfig {
    fn default() -> Self {
        WhisperCliConfig {
            program: None,
            model: None,
            flavor: None,
            args: None,
            language: None,
            timeout: Duration::from_secs(300),
            word_timestamps: true,
        }
    }
}

impl WhisperCliConfig {
    /// The environment fallback alone (`EDITROOM_WHISPER_BIN`, ...,
    /// `EDITROOM_WHISPER_ARGS`; see [`WHISPER_ENV_VARS`]). The same values
    /// come from [`AnalysisConfig::load`], settings file first.
    pub fn from_env() -> Self {
        AnalysisConfig::from_env().whisper_cli_config()
    }
}

#[derive(Debug, Clone)]
struct Resolved {
    program: PathBuf,
    flavor: CliFlavor,
}

/// A whisper-compatible CLI transcript provider.
#[derive(Debug, Clone)]
pub struct WhisperCli {
    config: WhisperCliConfig,
    resolved: Option<Resolved>,
    version: String,
    /// Set when the settings-file switch (`analysis.whisperEnabled`) turned
    /// transcription off: the provider reports itself unavailable with it.
    disabled: Option<String>,
}

impl WhisperCli {
    /// Builds a provider, resolving the program (explicit or on `PATH`) and
    /// its flavour once.
    ///
    /// This runs `<program> --help` synchronously with a 3 s timeout per
    /// candidate when the flavour is not configured — call it off the UI
    /// thread (e.g. from a worker or once at startup) so a slow or wedged
    /// binary cannot block a frame.
    pub fn new(config: WhisperCliConfig) -> Self {
        let resolved = match &config.program {
            Some(program) => Some(Resolved {
                program: program.clone(),
                flavor: config.flavor.unwrap_or_else(|| detect_flavor(program)),
            }),
            None => detect_program_in(&path_dirs())
                .map(|(program, flavor)| Resolved { program, flavor }),
        };
        let version = compute_version(&config, resolved.as_ref());
        WhisperCli {
            config,
            resolved,
            version,
            disabled: None,
        }
    }

    /// The provider for an [`AnalysisConfig`]: like [`WhisperCli::new`] on
    /// its CLI values, except that a config with `whisper_enabled == false`
    /// (the settings-file switch) resolves nothing and reports itself
    /// unavailable with a reason.
    pub fn from_config(config: &AnalysisConfig) -> Self {
        let cli = config.whisper_cli_config();
        if config.whisper_enabled {
            return WhisperCli::new(cli);
        }
        WhisperCli {
            version: compute_version(&cli, None),
            config: cli,
            resolved: None,
            disabled: Some(format!(
                "transcription is {}",
                disabled_reason(SETTINGS_WHISPER_ENABLED)
            )),
        }
    }

    /// The provider configured by [`AnalysisConfig::load`]: settings file
    /// first (`analysis.whisperBin`, `analysis.whisperModel`, ...), the
    /// `EDITROOM_WHISPER_*` environment variables as the fallback, with the
    /// program auto-detected from `PATH` when neither names one.
    pub fn discover() -> Self {
        WhisperCli::from_config(&AnalysisConfig::load())
    }

    /// The configuration this provider was built with.
    pub fn config(&self) -> &WhisperCliConfig {
        &self.config
    }

    /// The resolved CLI flavour, when a program was found.
    pub fn flavor(&self) -> Option<CliFlavor> {
        self.resolved.as_ref().map(|resolved| resolved.flavor)
    }

    /// The resolved program path, when one was found.
    pub fn program(&self) -> Option<&Path> {
        self.resolved
            .as_ref()
            .map(|resolved| resolved.program.as_path())
    }

    fn build_args(
        &self,
        request: &TranscriptRequest,
        work_dir: &Path,
        output_base: &Path,
    ) -> Vec<String> {
        let flavor = self
            .resolved
            .as_ref()
            .map(|resolved| resolved.flavor)
            .or(self.config.flavor)
            .unwrap_or(CliFlavor::WhisperCpp);
        let preset = preset_args(flavor, self.word_timestamps(request));
        // Extra arguments (no placeholder) are appended after the preset; a
        // list with a placeholder is a complete template (legacy
        // EDITROOM_WHISPER_ARGS) that replaces it.
        let (template, extra): (Vec<String>, Vec<String>) = match &self.config.args {
            Some(args)
                if args
                    .iter()
                    .any(|arg| contains_placeholder(arg, WHISPER_PLACEHOLDERS)) =>
            {
                (args.clone(), Vec::new())
            }
            Some(args) => (preset, args.clone()),
            None => (preset, Vec::new()),
        };
        let language = request
            .language
            .clone()
            .or_else(|| self.config.language.clone())
            .or_else(|| (flavor == CliFlavor::WhisperCpp).then(|| "auto".to_owned()));
        let model = self
            .config
            .model
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let input = request.asset_path.to_string_lossy().into_owned();
        let work = work_dir.to_string_lossy().into_owned();
        let output = output_base.to_string_lossy().into_owned();
        let language_value = language.as_deref().unwrap_or("");
        let vars = [
            ("input", input.as_str()),
            ("model", model.as_str()),
            ("language", language_value),
            ("output_dir", work.as_str()),
            ("output_base", output.as_str()),
        ];
        let mut out: Vec<String> = Vec::with_capacity(template.len() + extra.len());
        for token in template {
            if token == "{language}" && language.is_none() {
                // Drop the placeholder and the flag that would have taken it.
                if matches!(out.last().map(String::as_str), Some("-l" | "--language")) {
                    out.pop();
                }
                continue;
            }
            out.push(expand_placeholders(&token, &vars));
        }
        for token in &extra {
            out.push(expand_placeholders(token, &vars));
        }
        out
    }

    fn word_timestamps(&self, request: &TranscriptRequest) -> bool {
        request.word_timestamps && self.config.word_timestamps
    }
}

/// The argument template for a flavour.
fn preset_args(flavor: CliFlavor, word_timestamps: bool) -> Vec<String> {
    let args: Vec<&str> = match flavor {
        CliFlavor::WhisperCpp => {
            // Full JSON (-ojf) includes token-level timestamps; the parser
            // combines them into words.
            vec![
                "-m",
                "{model}",
                "-f",
                "{input}",
                "-l",
                "{language}",
                "-of",
                "{output_base}",
                if word_timestamps { "-ojf" } else { "-oj" },
            ]
        }
        CliFlavor::CTranslate2 => {
            let mut args = vec![
                "{input}",
                "--model",
                "{model}",
                "--output_dir",
                "{output_dir}",
                "--output_format",
                "json",
                "--language",
                "{language}",
            ];
            if word_timestamps {
                args.extend(["--word_timestamps", "True"]);
            }
            args
        }
        CliFlavor::OpenAIWhisper => {
            let mut args = vec![
                "{input}",
                "--model",
                "{model}",
                "--output_dir",
                "{output_dir}",
                "--output_format",
                "json",
                "--language",
                "{language}",
            ];
            if word_timestamps {
                args.extend(["--word_timestamps", "True"]);
            }
            args
        }
    };
    args.into_iter().map(str::to_owned).collect()
}

impl Provider for WhisperCli {
    fn name(&self) -> &str {
        "whisper-cli"
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn status(&self) -> ProviderStatus {
        if let Some(reason) = &self.disabled {
            return ProviderStatus::unavailable(self.name(), reason.clone());
        }
        let Some(resolved) = &self.resolved else {
            return ProviderStatus::unavailable(
                self.name(),
                format!(
                    "no whisper-compatible CLI found (set {SETTINGS_WHISPER_BIN} in the settings file or EDITROOM_WHISPER_BIN; looked on PATH for whisper-cli, whisper-ctranslate2, main, whisper); install whisper.cpp"
                ),
            );
        };
        let Some(model) = &self.config.model else {
            return ProviderStatus::unavailable(
                self.name(),
                format!(
                    "no whisper model configured (set {SETTINGS_WHISPER_MODEL} in the settings file or EDITROOM_WHISPER_MODEL; models are not bundled)"
                ),
            );
        };
        if !model.is_file() {
            return ProviderStatus::unavailable(
                self.name(),
                format!("whisper model file not found: {}", model.display()),
            );
        }
        if !is_executable(&resolved.program) {
            return ProviderStatus::unavailable(
                self.name(),
                format!(
                    "whisper CLI is not executable: {}",
                    resolved.program.display()
                ),
            );
        }
        ProviderStatus::available(self.name(), &self.version)
    }

    fn transcribe(&self, request: &TranscriptRequest) -> Result<Transcript> {
        let status = self.status();
        if !status.available {
            return Err(AnalysisError::Unavailable(
                status
                    .reason
                    .unwrap_or_else(|| "whisper CLI unavailable".to_owned()),
            ));
        }
        let resolved = self
            .resolved
            .as_ref()
            .ok_or_else(|| AnalysisError::Unavailable("whisper CLI unavailable".to_owned()))?;
        if !request.asset_path.is_file() {
            return Err(AnalysisError::InvalidInput(format!(
                "media file not found: {}",
                request.asset_path.display()
            )));
        }
        let work_root = default_cache_dir().join("work");
        cleanup_stale_work(&work_root);
        let work_dir = work_root.join(unique_stamp());
        create_private_dir(&work_dir)
            .map_err(|error| AnalysisError::Io(format!("{}: {error}", work_dir.display())))?;
        let _guard = WorkDirGuard(work_dir.clone());
        let stem = request
            .asset_path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "input".to_owned());
        let output_base = work_dir.join(&stem);
        // whisper.cpp's CLI decodes only wav/flac/mp3/ogg (miniaudio); for a
        // video container or another container with audio (mp4, mov, m4a, ...)
        // the audio is decoded through editroom-media into a 16 kHz mono WAV
        // in the private work directory first. Other flavours decode video
        // themselves, so the original path is passed through.
        let mut cli_request = request.clone();
        if resolved.flavor == CliFlavor::WhisperCpp && !is_whisper_cpp_audio(&request.asset_path) {
            cli_request.asset_path = extract_audio_input(&request.asset_path, &work_dir)?;
        }
        let args = self.build_args(&cli_request, &work_dir, &output_base);
        let output = run_command(&resolved.program, &args, self.config.timeout, self.name())?;
        let mut transcript = parse_outputs(&work_dir, &stem, &output)?;
        if transcript.language.is_empty() {
            transcript.language = request
                .language
                .clone()
                .or_else(|| self.config.language.clone())
                .unwrap_or_default();
        }
        transcript.provider = self.name().to_owned();
        transcript.provider_version = self.version.clone();
        Ok(transcript)
    }
}

/// Removes the per-call scratch directory even on failure.
struct WorkDirGuard(PathBuf);

impl Drop for WorkDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Containers whisper.cpp's CLI decodes itself (miniaudio).
const WHISPER_CPP_AUDIO_EXTENSIONS: &[&str] = &["wav", "flac", "mp3", "ogg"];
/// Sample rate of the WAV extracted for whisper.cpp (its native rate).
const EXTRACT_SAMPLE_RATE: u32 = 16_000;
/// Longest source duration the whisper.cpp WAV extraction accepts (4 hours).
/// Extraction decodes the whole audio into memory and writes a 16-bit WAV;
/// longer inputs are rejected with a clear error instead of risking memory
/// exhaustion.
const MAX_EXTRACT_SECONDS: f64 = 4.0 * 3600.0;
/// Work directories older than this are removed when a transcription starts
/// (a run killed before its guard could clean up leaves one behind).
const WORK_DIR_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Refuses a source longer than [`MAX_EXTRACT_SECONDS`], saying why.
fn check_extract_duration(asset_path: &Path, duration: Duration) -> Result<()> {
    let seconds = duration.as_secs_f64();
    if seconds > MAX_EXTRACT_SECONDS {
        let message = format!(
            "{} is {:.0} s long; whisper.cpp audio extraction is limited to {:.0} minutes (convert the audio to a single file and transcribe that instead)",
            asset_path.display(),
            seconds,
            MAX_EXTRACT_SECONDS / 60.0
        );
        eprintln!("editroom-analysis: {message}");
        return Err(AnalysisError::InvalidInput(message));
    }
    Ok(())
}

/// Removes work directories under `work_root` older than [`WORK_DIR_MAX_AGE`].
/// The age comes from the `<pid>-<nanos>-<counter>` name (`cache::unique_stamp`)
/// when it matches, else from the directory's modification time. Errors are
/// reported on stderr and never fail a transcription.
fn cleanup_stale_work(work_root: &Path) {
    let Ok(entries) = std::fs::read_dir(work_root) else {
        return;
    };
    let now_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_nanos())
        .unwrap_or(0);
    let max_age_nanos = WORK_DIR_MAX_AGE.as_nanos();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        let created_nanos = entry
            .file_name()
            .to_str()
            .and_then(stamp_nanos)
            .unwrap_or_else(|| {
                metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map(|delta| delta.as_nanos())
                    .unwrap_or(now_nanos)
            });
        if now_nanos.saturating_sub(created_nanos) > max_age_nanos {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => removed += 1,
                Err(error) => eprintln!(
                    "editroom-analysis: could not remove stale work directory {}: {error}",
                    path.display()
                ),
            }
        }
    }
    if removed > 0 {
        eprintln!(
            "editroom-analysis: removed {removed} stale whisper work dir(s) from {}",
            work_root.display()
        );
    }
}

/// The nanosecond timestamp in a `unique_stamp` directory name
/// (`<pid>-<nanos>-<counter>`).
fn stamp_nanos(name: &str) -> Option<u128> {
    let mut parts = name.split('-');
    let _pid = parts.next()?;
    let nanos = parts.next()?.parse::<u128>().ok()?;
    parts.next()?;
    parts.next().is_none().then_some(nanos)
}

fn is_whisper_cpp_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|extension| WHISPER_CPP_AUDIO_EXTENSIONS.contains(&extension.as_str()))
}

/// Returns the file path to hand to whisper.cpp: `asset_path` when it is an
/// audio container the CLI reads itself (or when FFmpeg cannot probe it at
/// all and the CLI should have its say), else a 16 kHz mono 16-bit WAV
/// decoded into `work_dir`. A file with no audio stream is a clear
/// `InvalidInput` error instead of a confusing CLI failure.
fn extract_audio_input(asset_path: &Path, work_dir: &Path) -> Result<PathBuf> {
    let info = match editroom_media::probe(asset_path) {
        Ok(info) => info,
        Err(_) => return Ok(asset_path.to_path_buf()),
    };
    if info.audio.is_none() {
        return Err(AnalysisError::InvalidInput(format!(
            "{} has no audio stream to transcribe",
            asset_path.display()
        )));
    }
    if info.duration.is_zero() {
        eprintln!(
            "editroom-analysis: {} reports no duration; extracting at most {:.0} s of audio",
            asset_path.display(),
            MAX_EXTRACT_SECONDS
        );
    }
    check_extract_duration(asset_path, info.duration)?;
    let to = if info.duration.is_zero() {
        Duration::from_secs_f64(MAX_EXTRACT_SECONDS)
    } else {
        info.duration + Duration::from_millis(250)
    };
    let pcm = editroom_media::decode_audio(asset_path, Duration::ZERO, to, EXTRACT_SAMPLE_RATE)
        .map_err(|error| {
            AnalysisError::Media(format!(
                "could not extract audio from {}: {error}",
                asset_path.display()
            ))
        })?;
    let channels = usize::from(pcm.channels.max(1));
    let frames = pcm.samples.len() / channels;
    let limit_frames = (MAX_EXTRACT_SECONDS * f64::from(EXTRACT_SAMPLE_RATE)) as usize;
    if frames > limit_frames {
        let message = format!(
            "{} extracted {frames} frames; whisper.cpp audio extraction is limited to {:.0} minutes",
            asset_path.display(),
            MAX_EXTRACT_SECONDS / 60.0
        );
        eprintln!("editroom-analysis: {message}");
        return Err(AnalysisError::InvalidInput(message));
    }
    let lead = (pcm.start.as_secs_f64() * f64::from(EXTRACT_SAMPLE_RATE))
        .round()
        .max(0.0) as usize;
    let data_bytes = (lead + frames)
        .checked_mul(2)
        .filter(|bytes| *bytes <= u32::MAX as usize - 64)
        .ok_or_else(|| AnalysisError::Media("audio is too long to extract".to_owned()))?;
    let mut bytes = Vec::with_capacity(44 + data_bytes);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
    bytes.extend_from_slice(&EXTRACT_SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(EXTRACT_SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes()); // block align
    bytes.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    bytes.resize(bytes.len() + lead * 2, 0);
    for frame in 0..frames {
        let mut sum = 0.0_f32;
        for channel in 0..channels {
            sum += pcm
                .samples
                .get(frame * channels + channel)
                .copied()
                .unwrap_or(0.0);
        }
        let value = (sum / channels as f32).clamp(-1.0, 1.0);
        let sample = (value * 32_767.0).round() as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    let extracted = work_dir.join("audio.wav");
    std::fs::write(&extracted, bytes)
        .map_err(|error| AnalysisError::Io(format!("{}: {error}", extracted.display())))?;
    Ok(extracted)
}

fn parse_outputs(work_dir: &Path, stem: &str, output: &CommandOutput) -> Result<Transcript> {
    let mut json_errors: Vec<String> = Vec::new();
    let candidates: Vec<PathBuf> = vec![
        work_dir.join(format!("{stem}.json")),
        work_dir.join("output.json"),
    ];
    let subtitle_candidates = vec![
        work_dir.join(format!("{stem}.srt")),
        work_dir.join(format!("{stem}.vtt")),
    ];
    for path in &candidates {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        match parse_whisper_json(&text) {
            Ok(transcript) => return Ok(transcript),
            Err(error) => json_errors.push(format!("{}: {error}", path.display())),
        }
    }
    let stdout = output.stdout.trim();
    if stdout.starts_with('{') || stdout.starts_with('[') {
        match parse_whisper_json(stdout) {
            Ok(transcript) => return Ok(transcript),
            Err(error) => json_errors.push(format!("stdout: {error}")),
        }
    }
    for path in &subtitle_candidates {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let parsed = if path.extension().is_some_and(|ext| ext == "vtt") {
            parse_vtt(&text)
        } else {
            parse_srt(&text)
        };
        match parsed {
            Ok(transcript) => return Ok(transcript),
            Err(error) => json_errors.push(format!("{}: {error}", path.display())),
        }
    }
    let stderr_tail = tail_of(output.stderr.trim(), 500);
    let mut message = format!(
        "whisper CLI produced no transcript output (looked for {stem}.json, {stem}.srt, {stem}.vtt in {})",
        work_dir.display()
    );
    if !json_errors.is_empty() {
        message.push_str("; parse errors: ");
        message.push_str(&json_errors.join("; "));
    }
    if !stderr_tail.is_empty() {
        message.push_str("; stderr: ");
        message.push_str(&stderr_tail);
    }
    Err(AnalysisError::Provider {
        provider: "whisper-cli".to_owned(),
        message,
    })
}

/// Version string for cache keys: flavour, program and model identity
/// (path + size + mtime), argument template and word-timestamp setting.
fn compute_version(config: &WhisperCliConfig, resolved: Option<&Resolved>) -> String {
    let mut input = String::new();
    match resolved {
        Some(resolved) => {
            input.push_str(resolved.flavor.as_str());
            input.push('\n');
            input.push_str(&file_identity(&resolved.program));
        }
        None => input.push_str("unresolved"),
    }
    input.push('\n');
    match &config.model {
        Some(model) => input.push_str(&file_identity(model)),
        None => input.push_str("no-model"),
    }
    input.push('\n');
    match &config.args {
        Some(args) => input.push_str(&args.join("\u{1f}")),
        None => input.push_str("preset"),
    }
    input.push_str(&format!(
        "\nlang={}\nword={}",
        config.language.as_deref().unwrap_or("auto"),
        config.word_timestamps
    ));
    format!("whisper-cli/v3/{:016x}", fnv1a64(input.as_bytes()))
}

fn file_identity(path: &Path) -> String {
    let meta = std::fs::metadata(path);
    match meta {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|delta| delta.as_secs())
                .unwrap_or(0);
            format!("{}:{}:{modified}", path.display(), meta.len())
        }
        Err(_) => format!("{}:missing", path.display()),
    }
}

/// Searches `dirs` in order for a whisper-compatible CLI, checking candidate
/// names in priority order (`whisper-cli`, `whisper-ctranslate2`, `main`,
/// `whisper`). Generic names (`main`, `whisper`) must answer `--help` with
/// something that mentions whisper so an unrelated binary is not picked up.
pub fn detect_program_in(dirs: &[PathBuf]) -> Option<(PathBuf, CliFlavor)> {
    let candidates = ["whisper-cli", "whisper-ctranslate2", "main", "whisper"];
    for dir in dirs {
        for name in candidates {
            let candidate = dir.join(executable_name(name));
            if !is_executable(&candidate) {
                continue;
            }
            let help = probe_help(&candidate);
            let help_lower = help.to_lowercase();
            let generic = name == "main" || name == "whisper";
            if generic && !help_lower.contains("whisper") {
                continue;
            }
            let flavor =
                if help_lower.contains("ctranslate2") || help_lower.contains("faster-whisper") {
                    CliFlavor::CTranslate2
                } else if help_lower.contains("whisper.cpp") {
                    CliFlavor::WhisperCpp
                } else {
                    match name {
                        "whisper-ctranslate2" => CliFlavor::CTranslate2,
                        "whisper-cli" | "main" => CliFlavor::WhisperCpp,
                        _ => CliFlavor::OpenAIWhisper,
                    }
                };
            return Some((candidate, flavor));
        }
    }
    None
}

/// The flavour of an explicit program path: what `--help` says, else the
/// file name. A `whisper` binary whose help does not mention whisper.cpp or
/// CTranslate2 is the Python `openai-whisper` CLI, not whisper.cpp.
fn detect_flavor(program: &Path) -> CliFlavor {
    let help = probe_help(program).to_lowercase();
    if help.contains("ctranslate2") || help.contains("faster-whisper") {
        return CliFlavor::CTranslate2;
    }
    if help.contains("whisper.cpp") || help.contains("whisper-cpp") {
        return CliFlavor::WhisperCpp;
    }
    let file_name = program
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if file_name.contains("ctranslate2") {
        CliFlavor::CTranslate2
    } else if file_name.contains("whisper-cli")
        || file_name == "main"
        || file_name.starts_with("main-")
        || file_name.contains("whisper.cpp")
        || file_name.contains("whisper-cpp")
    {
        CliFlavor::WhisperCpp
    } else {
        CliFlavor::OpenAIWhisper
    }
}

/// Runs `program --help` with a short timeout and returns stdout + stderr
/// (empty when it cannot run).
fn probe_help(program: &Path) -> String {
    let args = vec!["--help".to_owned()];
    match run_command_status(program, &args, Duration::from_secs(3), "whisper-cli") {
        Ok((output, _)) => format!("{}\n{}", output.stdout, output.stderr),
        Err(_) => String::new(),
    }
}

/// Parses a whisper.cpp full/reduced JSON document, a whisper-ctranslate2 /
/// openai-whisper JSON document (with `segments` and `words`), or a bare
/// `{"words": [...]}` object, into a [`Transcript`].
pub fn parse_whisper_json(text: &str) -> Result<Transcript> {
    let root: Value = serde_json::from_str(text.trim()).map_err(|error| {
        AnalysisError::InvalidInput(format!("transcript JSON is malformed: {error}"))
    })?;
    let language = root
        .pointer("/result/language")
        .and_then(Value::as_str)
        .or_else(|| root.get("language").and_then(Value::as_str))
        .or_else(|| root.pointer("/params/language").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let mut transcript = Transcript {
        language,
        ..Transcript::default()
    };
    if let Some(segments) = root.get("segments").and_then(Value::as_array) {
        parse_standard_segments(segments, &mut transcript);
    } else if let Some(entries) = root.get("transcription").and_then(Value::as_array) {
        parse_whisper_cpp_segments(entries, &mut transcript);
    } else if let Some(words) = root.get("words").and_then(Value::as_array) {
        transcript.words = words.iter().filter_map(parse_word_value).collect();
    } else if let Some(entries) = root.as_array() {
        parse_standard_segments(entries, &mut transcript);
    } else {
        return Err(AnalysisError::InvalidInput(
            "transcript JSON has no transcription, segments or words".to_owned(),
        ));
    }
    normalize_transcript(&mut transcript);
    Ok(transcript)
}

fn parse_standard_segments(segments: &[Value], transcript: &mut Transcript) {
    for segment in segments {
        let Some(map) = segment.as_object() else {
            continue;
        };
        let (start, end) = pair_from_segment(map)
            .map(|(start, end)| (round_time(start), round_time(end)))
            .unwrap_or((0.0, 0.0));
        let text = map
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let mut words: Vec<Word> = map
            .get("words")
            .and_then(Value::as_array)
            .map(|words| words.iter().filter_map(parse_word_value).collect())
            .unwrap_or_default();
        if words.is_empty()
            && let Some(tokens) = map.get("tokens").and_then(Value::as_array)
            && let Some(from_tokens) = words_from_token_values(tokens, start, end)
        {
            words = from_tokens;
        }
        if words.is_empty() && !text.is_empty() {
            words = split_words(&text, start, end);
        }
        transcript.words.extend(words);
        let segment_text = if text.is_empty() {
            join_words(
                transcript
                    .words
                    .iter()
                    .filter(|word| word.start >= start && word.end <= end)
                    .map(|word| word.text.as_str()),
            )
        } else {
            text
        };
        transcript.segments.push(Segment {
            start,
            end,
            text: segment_text,
        });
    }
}

fn parse_whisper_cpp_segments(entries: &[Value], transcript: &mut Transcript) {
    for entry in entries {
        let Some(map) = entry.as_object() else {
            continue;
        };
        let (start, end) = map
            .get("offsets")
            .and_then(ms_pair)
            .or_else(|| map.get("timestamps").and_then(timestamp_pair))
            .map(|(start, end)| (round_time(start), round_time(end)))
            .unwrap_or((0.0, 0.0));
        let text = map
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let words = map
            .get("tokens")
            .and_then(Value::as_array)
            .and_then(|tokens| words_from_token_values(tokens, start, end))
            .filter(|words| !words.is_empty())
            .unwrap_or_else(|| split_words(&text, start, end));
        transcript.words.extend(words);
        transcript.segments.push(Segment { start, end, text });
    }
}

/// Converts whisper.cpp token objects into words: tokens that begin with
/// whitespace start a new word; punctuation tokens attach to the word before.
fn words_from_token_values(tokens: &[Value], seg_start: f64, seg_end: f64) -> Option<Vec<Word>> {
    struct RawToken {
        text: String,
        start: f64,
        end: f64,
        confidence: Option<f64>,
    }
    let mut raw: Vec<RawToken> = Vec::new();
    // Whisper.cpp's t0/t1 are in 10 ms units; some wrappers emit
    // milliseconds. Pick the scale that lands inside the segment.
    let max_t1 = tokens
        .iter()
        .filter_map(|token| token.get("t1").and_then(Value::as_f64))
        .fold(0.0_f64, f64::max);
    let raw_scale =
        if seg_end > 0.0 && max_t1 * 0.01 > seg_end + 0.5 && max_t1 * 0.001 <= seg_end + 0.5 {
            0.001
        } else {
            0.01
        };
    for token in tokens {
        let Some(map) = token.as_object() else {
            continue;
        };
        let text = map
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if text.trim().is_empty() || is_special_token(&text) {
            continue;
        }
        let (start, end) = if let Some((from, to)) = map.get("offsets").and_then(ms_pair) {
            (from, to)
        } else if let Some((from, to)) = map.get("timestamps").and_then(timestamp_pair) {
            (from, to)
        } else if let (Some(t0), Some(t1)) = (
            map.get("t0").and_then(Value::as_f64),
            map.get("t1").and_then(Value::as_f64),
        ) {
            (t0 * raw_scale, t1 * raw_scale)
        } else if let Some((from, to)) = pair_from_segment(map) {
            (from, to)
        } else {
            continue;
        };
        let confidence = map
            .get("p")
            .or_else(|| map.get("probability"))
            .or_else(|| map.get("confidence"))
            .and_then(Value::as_f64)
            .map(|value| value.clamp(0.0, 1.0));
        raw.push(RawToken {
            text,
            start: round_time(start),
            end: round_time(end),
            confidence,
        });
    }
    if raw.is_empty() {
        return None;
    }
    let mut words: Vec<Word> = Vec::new();
    let mut current: Option<Word> = None;
    let seg_lo = seg_start.min(seg_end);
    let seg_hi = seg_end.max(seg_start);
    for token in raw {
        let trimmed = token.text.trim().to_owned();
        if trimmed.is_empty() {
            continue;
        }
        // A punctuation-only token joins the word before it (whisper.cpp
        // can emit ASCII "," as its own token between CJK tokens); current
        // is usually None after a CJK token, so the previous Word in the
        // list is extended too. No punctuation-only Word is produced.
        if !trimmed.chars().any(char::is_alphanumeric) {
            let end = round_time(token.end.clamp(seg_lo, seg_hi));
            if let Some(word) = current.as_mut() {
                word.text.push_str(&trimmed);
                word.end = word.end.max(end);
            } else if let Some(last) = words.last_mut() {
                last.text.push_str(&trimmed);
                last.end = last.end.max(end);
            }
            continue;
        }
        // Chinese/Japanese tokens carry no leading spaces: each CJK
        // ideograph/kana becomes its own word (time split inside the token
        // proportionally), otherwise the whole sentence would collapse into
        // one word and CJK phrase search could not match.
        if trimmed.chars().any(is_cjk_char) {
            if let Some(word) = current.take() {
                words.push(word);
            }
            let units = word_units(&trimmed);
            let weights: Vec<usize> = units
                .iter()
                .map(|unit| {
                    unit.chars()
                        .filter(|ch| ch.is_alphanumeric())
                        .count()
                        .max(1)
                })
                .collect();
            let total = weights.iter().sum::<usize>().max(1);
            let span = (token.end - token.start).max(0.0);
            let mut cursor = token.start;
            for (index, unit) in units.iter().enumerate() {
                let unit_end = if index + 1 == units.len() {
                    token.end.max(cursor)
                } else {
                    cursor + span * weights[index] as f64 / total as f64
                };
                if unit.chars().any(char::is_alphanumeric) {
                    let start = round_time(cursor.clamp(seg_lo, seg_hi));
                    let end = round_time(unit_end.clamp(start, seg_hi.max(start)));
                    words.push(Word {
                        start,
                        end,
                        text: unit.clone(),
                        confidence: token.confidence,
                    });
                } else if let Some(last) = words.last_mut() {
                    // Punctuation attaches to the word before it.
                    last.text.push_str(unit);
                    last.end = last.end.max(round_time(unit_end.clamp(seg_lo, seg_hi)));
                }
                cursor = unit_end;
            }
            continue;
        }
        let starts_new = token.text.starts_with(char::is_whitespace);
        match current.as_mut() {
            Some(word) if !starts_new => {
                word.text.push_str(&trimmed);
                word.end = word.end.max(token.end);
                if let (Some(prev), Some(next)) = (word.confidence, token.confidence) {
                    word.confidence = Some((prev + next) / 2.0);
                }
            }
            _ => {
                if let Some(word) = current.take() {
                    words.push(word);
                }
                let start = token.start.clamp(seg_lo, seg_hi);
                let end = token.end.clamp(start, seg_hi.max(start));
                current = Some(Word {
                    start,
                    end,
                    text: trimmed,
                    confidence: token.confidence,
                });
            }
        }
    }
    if let Some(word) = current {
        words.push(word);
    }
    words.retain(|word| !word.text.trim().is_empty());
    Some(words)
}

fn is_special_token(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with("[_") && trimmed.ends_with(']'))
        || (trimmed.starts_with("<|") && trimmed.ends_with("|>"))
        || (trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && !trimmed.chars().any(|ch| ch.is_alphanumeric()))
}

fn parse_word_value(value: &Value) -> Option<Word> {
    let map = value.as_object()?;
    let text = map
        .get("word")
        .or_else(|| map.get("text"))
        .and_then(Value::as_str)?
        .trim()
        .to_owned();
    if text.is_empty() {
        return None;
    }
    let (start, end) = pair_from_segment(map)
        .or_else(|| map.get("offsets").and_then(ms_pair))
        .or_else(|| map.get("timestamps").and_then(timestamp_pair))?;
    let (start, end) = (round_time(start), round_time(end));
    let confidence = map
        .get("probability")
        .or_else(|| map.get("p"))
        .or_else(|| map.get("confidence"))
        .and_then(Value::as_f64)
        .map(|value| value.clamp(0.0, 1.0));
    Some(Word {
        start,
        end,
        text,
        confidence,
    })
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn pair_from_segment(map: &serde_json::Map<String, Value>) -> Option<(f64, f64)> {
    let start = map.get("start").and_then(number)?;
    let end = map.get("end").and_then(number)?;
    Some((start, end))
}

fn ms_pair(value: &Value) -> Option<(f64, f64)> {
    let from = value.get("from").and_then(number)? / 1000.0;
    let to = value.get("to").and_then(number)? / 1000.0;
    Some((from, to))
}

fn timestamp_pair(value: &Value) -> Option<(f64, f64)> {
    let from = parse_timestamp(value.get("from")?.as_str()?)?;
    let to = parse_timestamp(value.get("to")?.as_str()?)?;
    Some((from, to))
}

/// Parses SubRip subtitles (`.srt`) into segments with word timing split
/// proportionally inside each cue.
pub fn parse_srt(text: &str) -> Result<Transcript> {
    let blocks = text_blocks(text);
    let mut segments = Vec::new();
    for block in blocks {
        let Some(timing_index) = block.iter().position(|line| line.contains("-->")) else {
            continue;
        };
        let (start, end) = parse_timing_line(&block[timing_index]).ok_or_else(|| {
            AnalysisError::InvalidInput(format!(
                "SRT timing line is not usable: {}",
                block[timing_index]
            ))
        })?;
        let body = clean_cue_text(&block[timing_index + 1..]);
        if body.is_empty() {
            continue;
        }
        segments.push(Segment {
            start,
            end,
            text: body,
        });
    }
    if segments.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "SRT has no cues with timing".to_owned(),
        ));
    }
    let mut transcript = Transcript {
        segments,
        ..Default::default()
    };
    normalize_transcript(&mut transcript);
    Ok(transcript)
}

/// Parses WebVTT subtitles (`.vtt`) into segments with word timing split
/// proportionally inside each cue.
pub fn parse_vtt(text: &str) -> Result<Transcript> {
    let blocks = text_blocks(text);
    let mut segments = Vec::new();
    for block in blocks {
        let first = block.first().map(String::as_str).unwrap_or_default();
        if first.starts_with("WEBVTT")
            || first.starts_with("NOTE")
            || first.starts_with("STYLE")
            || first.starts_with("REGION")
        {
            continue;
        }
        let Some(timing_index) = block.iter().position(|line| line.contains("-->")) else {
            continue;
        };
        let (start, end) = parse_timing_line(&block[timing_index]).ok_or_else(|| {
            AnalysisError::InvalidInput(format!(
                "VTT timing line is not usable: {}",
                block[timing_index]
            ))
        })?;
        let body = clean_cue_text(&block[timing_index + 1..]);
        if body.is_empty() {
            continue;
        }
        segments.push(Segment {
            start,
            end,
            text: body,
        });
    }
    if segments.is_empty() {
        return Err(AnalysisError::InvalidInput(
            "VTT has no cues with timing".to_owned(),
        ));
    }
    let mut transcript = Transcript {
        segments,
        ..Default::default()
    };
    normalize_transcript(&mut transcript);
    Ok(transcript)
}

fn text_blocks(text: &str) -> Vec<Vec<String>> {
    let normalised = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in normalised.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if !current.is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
        } else {
            current.push(trimmed.to_owned());
        }
    }
    if !current.is_empty() {
        blocks.push(current);
    }
    blocks
}

fn parse_timing_line(line: &str) -> Option<(f64, f64)> {
    let (left, right) = line.split_once("-->")?;
    let start = parse_timestamp(left)?;
    let end_token = right.split_whitespace().next()?;
    let end = parse_timestamp(end_token)?;
    Some((start, end))
}

/// Joins cue text lines, dropping `<...>`/`{\an8}`-style markup.
fn clean_cue_text(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        let mut cleaned = String::new();
        let mut skip_until: Option<char> = None;
        for ch in line.chars() {
            match skip_until {
                Some(close) => {
                    if ch == close {
                        skip_until = None;
                    }
                }
                None if ch == '<' => skip_until = Some('>'),
                None if ch == '{' => skip_until = Some('}'),
                None => cleaned.push(ch),
            }
        }
        let cleaned = cleaned.trim();
        if cleaned.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(cleaned);
    }
    out
}

/// Parses a JSON transcript document, choosing no format: convenience alias
/// for [`parse_whisper_json`].
pub fn parse_transcript_json(text: &str) -> Result<Transcript> {
    parse_whisper_json(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_whisper_cpp_json_with_tokens() {
        let json = r#"{
            "result": {"language": "en"},
            "transcription": [
                {
                    "timestamps": {"from": "00:00:00,000", "to": "00:00:01,500"},
                    "offsets": {"from": 0, "to": 1500},
                    "text": " Okay guys, we're on the way.",
                    "tokens": [
                        {"text": " Okay", "t0": 0, "t1": 30, "p": 0.9},
                        {"text": " guys", "t0": 35, "t1": 60, "p": 0.8},
                        {"text": ",", "t0": 60, "t1": 65, "p": 0.7},
                        {"text": " we're", "t0": 70, "t1": 95, "p": 0.9},
                        {"text": " on", "t0": 100, "t1": 115, "p": 0.9},
                        {"text": " the", "t0": 120, "t1": 135, "p": 0.9},
                        {"text": " way", "t0": 140, "t1": 160, "p": 0.9},
                        {"text": ".", "t0": 160, "t1": 165, "p": 0.9},
                        {"text": "[_TT_123]", "t0": 0, "t1": 0}
                    ]
                }
            ]
        }"#;
        let transcript = parse_whisper_json(json).expect("parse");
        assert_eq!(transcript.language, "en");
        let words: Vec<&str> = transcript
            .words
            .iter()
            .map(|word| word.text.as_str())
            .collect();
        assert_eq!(words, vec!["Okay", "guys,", "we're", "on", "the", "way."]);
        assert_eq!(transcript.words[0].start, 0.0);
        assert!((transcript.words[0].end - 0.3).abs() < 1e-9);
        assert!(transcript.words[0].confidence.is_some());
        assert_eq!(transcript.segments.len(), 1);
        assert_eq!(transcript.segments[0].end, 1.5);
    }

    #[test]
    fn parses_ctranslate2_json_with_words() {
        let json = r#"{
            "language": "fr",
            "segments": [
                {"start": 0.0, "end": 2.0, "text": " Bonjour le monde.", "words": [
                    {"start": 0.0, "end": 0.6, "word": "Bonjour", "probability": 0.95},
                    {"start": 0.7, "end": 0.9, "word": "le", "probability": 0.9},
                    {"start": 1.0, "end": 1.7, "word": "monde.", "probability": 0.9}
                ]}
            ]
        }"#;
        let transcript = parse_whisper_json(json).expect("parse");
        assert_eq!(transcript.language, "fr");
        assert_eq!(transcript.words.len(), 3);
        assert_eq!(transcript.words[2].text, "monde.");
        assert_eq!(transcript.words[0].confidence, Some(0.95));
    }

    #[test]
    fn falls_back_to_even_word_split_without_words_or_tokens() {
        let json = r#"{"segments":[{"start":1.0,"end":2.0,"text":"one two three four"}]}"#;
        let transcript = parse_whisper_json(json).expect("parse");
        assert_eq!(transcript.words.len(), 4);
        assert_eq!(transcript.words[0].start, 1.0);
        assert_eq!(transcript.words[3].end, 2.0);
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(parse_whisper_json("{").is_err());
        assert!(parse_whisper_json(r#"{"nothing": true}"#).is_err());
    }

    #[test]
    fn parses_srt_and_strips_markup() {
        let srt = "1\n00:00:00,000 --> 00:00:01,500\n<i>Hello</i> world\n\n2\n00:00:02,000 --> 00:00:03,000\nSecond cue\nwith a line break\n";
        let transcript = parse_srt(srt).expect("srt");
        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].text, "Hello world");
        assert_eq!(transcript.segments[1].text, "Second cue with a line break");
        assert_eq!(transcript.words[0].text, "Hello");
        assert!(transcript.words.len() >= 4);
        assert!(parse_srt("no cues here").is_err());
    }

    #[test]
    fn parses_vtt_and_strips_voice_tags() {
        let vtt = "WEBVTT\n\n00:00.000 --> 00:01.000 align:start\n<v Speaker>Hi there</v>\n\nNOTE ignored\n\ncue-2\n00:00:02.000 --> 00:00:03.000\nAgain\n";
        let transcript = parse_vtt(vtt).expect("vtt");
        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].text, "Hi there");
        assert_eq!(transcript.segments[1].text, "Again");
    }

    #[test]
    fn extra_args_append_to_the_preset_while_a_template_replaces_it() {
        let base = WhisperCliConfig {
            program: None,
            model: Some(PathBuf::from("/models/m.bin")),
            flavor: Some(CliFlavor::WhisperCpp),
            args: None,
            language: None,
            timeout: Duration::from_secs(5),
            word_timestamps: true,
        };
        let request = TranscriptRequest::new("/x/clip.wav");
        let cli = WhisperCli::new(base.clone());
        let preset = cli.build_args(&request, Path::new("/w"), Path::new("/w/clip"));
        assert!(preset.contains(&"-ojf".to_owned()));
        assert!(preset.contains(&"-m".to_owned()));

        // `analysis.whisperArgs` without a placeholder is extra arguments:
        // appended after the preset, leaving the preset intact.
        let cli = WhisperCli::new(WhisperCliConfig {
            args: Some(vec!["-t".to_owned(), "8".to_owned(), "-ng".to_owned()]),
            ..base.clone()
        });
        let args = cli.build_args(&request, Path::new("/w"), Path::new("/w/clip"));
        assert_eq!(&args[..preset.len()], &preset[..]);
        assert_eq!(
            &args[preset.len()..],
            &["-t".to_owned(), "8".to_owned(), "-ng".to_owned()]
        );

        // With a placeholder the list is a full template (the legacy
        // EDITROOM_WHISPER_ARGS meaning) and replaces the preset.
        let cli = WhisperCli::new(WhisperCliConfig {
            args: Some(vec![
                "-m".to_owned(),
                "{model}".to_owned(),
                "-f".to_owned(),
                "{input}".to_owned(),
            ]),
            ..base.clone()
        });
        let args = cli.build_args(&request, Path::new("/w"), Path::new("/w/clip"));
        assert_eq!(
            args,
            vec![
                "-m".to_owned(),
                "/models/m.bin".to_owned(),
                "-f".to_owned(),
                "/x/clip.wav".to_owned()
            ]
        );

        // A configured default language is part of the provider version, so
        // changing `analysis.whisperLanguage` invalidates cached transcripts.
        let auto_version = WhisperCli::new(base.clone()).version().to_owned();
        let zh = WhisperCli::new(WhisperCliConfig {
            language: Some("zh".to_owned()),
            ..base
        });
        assert_ne!(auto_version, zh.version());
    }

    #[test]
    fn preset_args_and_language_placeholder_handling() {
        let cfg = WhisperCliConfig {
            program: None,
            model: Some(PathBuf::from("/no/model.bin")),
            flavor: Some(CliFlavor::WhisperCpp),
            args: None,
            language: None,
            timeout: Duration::from_secs(5),
            word_timestamps: true,
        };
        let cli = WhisperCli::new(cfg);
        let request = TranscriptRequest::new("/x/clip.mp4");
        let args = cli.build_args(&request, Path::new("/w"), Path::new("/w/clip"));
        assert!(args.contains(&"-ojf".to_owned()));
        let lang = args.iter().position(|arg| arg == "-l").expect("-l");
        assert_eq!(args[lang + 1], "auto");
        // CTranslate2 without a language drops "--language {language}".
        let ct = WhisperCli::new(WhisperCliConfig {
            program: None,
            model: Some(PathBuf::from("/no/model.bin")),
            flavor: Some(CliFlavor::CTranslate2),
            args: None,
            language: None,
            timeout: Duration::from_secs(5),
            word_timestamps: true,
        });
        let args = ct.build_args(&request, Path::new("/w"), Path::new("/w/clip"));
        assert!(!args.iter().any(|arg| arg == "--language"));
        assert!(args.contains(&"--word_timestamps".to_owned()));
        assert!(!args.contains(&"{language}".to_owned()));
    }

    #[test]
    fn placeholder_expansion_is_single_pass_for_paths_with_braces() {
        let cli = WhisperCli::new(WhisperCliConfig {
            program: None,
            model: Some(PathBuf::from("/models/m.bin")),
            flavor: Some(CliFlavor::WhisperCpp),
            args: None,
            language: None,
            timeout: Duration::from_secs(5),
            word_timestamps: false,
        });
        let request = TranscriptRequest::new("/media/{model}/clip.mp4");
        let args = cli.build_args(&request, Path::new("/work"), Path::new("/work/clip"));
        let input_at = args.iter().position(|arg| arg == "-f").expect("-f");
        assert_eq!(args[input_at + 1], "/media/{model}/clip.mp4");
        let model_at = args.iter().position(|arg| arg == "-m").expect("-m");
        assert_eq!(args[model_at + 1], "/models/m.bin");
    }

    #[test]
    fn file_output_takes_priority_over_stdout_json() {
        let dir = std::env::temp_dir().join(format!(
            "editroom-whisper-priority-{}",
            crate::cache::unique_stamp()
        ));
        std::fs::create_dir_all(&dir).expect("work dir");
        let file_json = r#"{"segments":[{"start":0.0,"end":1.0,"text":"from file"}]}"#;
        std::fs::write(dir.join("clip.json"), file_json).expect("write json");
        let output = CommandOutput {
            stdout: r#"{"segments":[{"start":0.0,"end":1.0,"text":"from stdout"}]}"#.to_owned(),
            stderr: String::new(),
            code: None,
        };
        let transcript = parse_outputs(&dir, "clip", &output).expect("parse");
        assert!(
            transcript.text().contains("from file"),
            "{}",
            transcript.text()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_cjk_tokens_into_separate_words_and_finds_chinese_phrases() {
        let json = r#"{
            "result": {"language": "zh"},
            "transcription": [
                {
                    "offsets": {"from": 0, "to": 2400},
                    "text": " 今天天气很好，我们一起去公园散步吧。",
                    "tokens": [
                        {"text": " 今天", "offsets": {"from": 0, "to": 600}, "p": 0.9},
                        {"text": "天气", "offsets": {"from": 600, "to": 1000}, "p": 0.9},
                        {"text": "很好", "offsets": {"from": 1000, "to": 1400}, "p": 0.8},
                        {"text": "，", "offsets": {"from": 1400, "to": 1500}, "p": 0.9},
                        {"text": "我们", "offsets": {"from": 1500, "to": 1900}, "p": 0.9},
                        {"text": "一起", "offsets": {"from": 1900, "to": 2200}, "p": 0.9},
                        {"text": "去", "offsets": {"from": 2200, "to": 2400}, "p": 0.9},
                        {"text": "公园", "offsets": {"from": 2400, "to": 2700}, "p": 0.9},
                        {"text": "散步", "offsets": {"from": 2700, "to": 3000}, "p": 0.9},
                        {"text": "[_TT_1]", "offsets": {"from": 0, "to": 0}}
                    ]
                }
            ]
        }"#;
        let transcript = parse_whisper_json(json).expect("parse");
        let words: Vec<&str> = transcript.words.iter().map(|w| w.text.as_str()).collect();
        assert!(words.len() > 4, "CJK tokens must not collapse: {words:?}");
        assert_eq!(words[0], "今");
        assert_eq!(words[1], "天");
        assert!(words.contains(&"好，"), "{words:?}");
        // Displayed text has no spaces between CJK neighbours.
        assert!(
            transcript.text().starts_with("今天天气很好，"),
            "{}",
            transcript.text()
        );
        assert!(transcript.says("天气", false));
        assert!(transcript.says("公园", false));
        assert!(transcript.says("公园散步", false));
        let hits = crate::transcript::search_transcript(&transcript, "天气", None, false);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].start - 0.6).abs() < 1e-6, "{:?}", hits[0]);
        assert!(transcript.snippet("天气", false).is_some());
        assert!(!transcript.occurrences("天气").is_empty());
    }

    #[test]
    fn ascii_punctuation_tokens_join_the_previous_word_and_keep_phrases_searchable() {
        // The real whisper.cpp Chinese token stream: the comma is its own
        // token with no leading space and no CJK character.
        let json = r#"{
            "result": {"language": "zh"},
            "transcription": [
                {
                    "offsets": {"from": 0, "to": 1200},
                    "text": "很好,我们",
                    "tokens": [
                        {"text": "很好", "offsets": {"from": 0, "to": 600}, "p": 0.9},
                        {"text": ",", "offsets": {"from": 600, "to": 700}, "p": 0.9},
                        {"text": "我们", "offsets": {"from": 700, "to": 1200}, "p": 0.9}
                    ]
                }
            ]
        }"#;
        let transcript = parse_whisper_json(json).expect("parse");
        let words: Vec<&str> = transcript.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, vec!["很", "好,", "我", "们"], "{words:?}");
        assert!(
            transcript
                .words
                .iter()
                .all(|word| word.text.chars().any(char::is_alphanumeric)),
            "no punctuation-only word: {words:?}"
        );
        assert_eq!(transcript.text(), "很好,我们");
        // The merged punctuation token extends the previous word's end.
        assert!(
            (transcript.words[1].end - 0.7).abs() < 1e-6,
            "{:?}",
            transcript.words[1]
        );
        // Phrases across the comma match (`tokens()` drops the punctuation).
        assert!(transcript.says("很好我们", false));
        assert!(transcript.says("好我", false));
        let hits = crate::transcript::search_transcript(&transcript, "很好我们", None, false);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].context.contains("很好,我们") || hits[0].context.contains("好,"));
        assert_eq!(transcript.occurrences("好我").len(), 1);
        assert!(transcript.snippet("很好我们", false).is_some());
    }

    #[test]
    fn stale_work_directories_are_removed_and_fresh_ones_kept() {
        let base = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("editroom-analysis-cleanup"))
            .join("editroom-analysis-tests")
            .join(format!("cleanup-{}", crate::cache::unique_stamp()));
        let root = base.join("work");
        std::fs::create_dir_all(&root).expect("work root");
        let now_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|delta| delta.as_nanos())
            .unwrap_or(0);
        let old = root.join(format!("1-{}-0", now_nanos - 25 * 3600 * 1_000_000_000));
        let fresh = root.join(crate::cache::unique_stamp());
        std::fs::create_dir_all(&old).expect("old dir");
        std::fs::create_dir_all(&fresh).expect("fresh dir");
        std::fs::write(old.join("audio.wav"), b"leftover").expect("leftover file");
        std::fs::write(root.join("not-a-dir"), b"x").expect("file");
        cleanup_stale_work(&root);
        assert!(!old.exists(), "stale work dir must be removed");
        assert!(fresh.exists(), "fresh work dir must be kept");
        assert!(root.join("not-a-dir").exists(), "files are left alone");
        cleanup_stale_work(&root.join("does-not-exist"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn extraction_duration_limit_is_reported_clearly() {
        let path = Path::new("/media/long.mov");
        assert!(check_extract_duration(path, Duration::from_secs(3600)).is_ok());
        let error =
            check_extract_duration(path, Duration::from_secs_f64(MAX_EXTRACT_SECONDS + 1.0))
                .expect_err("over the limit");
        match error {
            AnalysisError::InvalidInput(message) => {
                assert!(message.contains("limited to 240 minutes"), "{message}");
                assert!(message.contains("/media/long.mov"), "{message}");
            }
            other => panic!("expected InvalidInput, got {other:?}"),
        }
    }

    #[test]
    fn missing_model_and_missing_program_report_reasons() {
        let cli = WhisperCli::new(WhisperCliConfig {
            program: Some(PathBuf::from("/nonexistent/whisper-cli")),
            model: None,
            ..WhisperCliConfig::default()
        });
        let status = cli.status();
        assert!(!status.available);
        assert!(
            status
                .reason
                .unwrap()
                .contains("no whisper model configured")
        );
        let cli = WhisperCli::new(WhisperCliConfig {
            program: Some(PathBuf::from("/nonexistent/whisper-cli")),
            model: Some(PathBuf::from("/nonexistent/model.bin")),
            ..WhisperCliConfig::default()
        });
        let status = cli.status();
        assert!(!status.available);
        assert!(status.reason.unwrap().contains("model file not found"));
    }
}
