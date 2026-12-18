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
use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

use crate::cache::{create_private_dir, fnv1a64, unique_stamp};
use crate::error::{AnalysisError, Result};
use crate::provider::{Provider, ProviderStatus, TranscriptRequest};
use crate::tags::{
    CommandOutput, executable_name, expand_placeholders, is_executable, path_dirs, run_command,
    run_command_status, tail_of,
};
use crate::transcript::{
    Segment, Transcript, Word, normalize_transcript, parse_timestamp, round_time, split_words,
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
    /// Reads the configuration from the environment: `EDITROOM_WHISPER_BIN`,
    /// `EDITROOM_WHISPER_MODEL`, `EDITROOM_WHISPER_FLAVOR`,
    /// `EDITROOM_WHISPER_LANGUAGE`, `EDITROOM_WHISPER_TIMEOUT_SECS`,
    /// `EDITROOM_WHISPER_ARGS` (whitespace-separated template).
    pub fn from_env() -> Self {
        let mut config = WhisperCliConfig::default();
        if let Some(bin) = non_empty_env("EDITROOM_WHISPER_BIN") {
            config.program = Some(PathBuf::from(bin));
        }
        if let Some(model) = non_empty_env("EDITROOM_WHISPER_MODEL") {
            config.model = Some(PathBuf::from(model));
        }
        if let Some(flavor) = non_empty_env("EDITROOM_WHISPER_FLAVOR") {
            config.flavor = CliFlavor::parse(&flavor);
        }
        if let Some(language) = non_empty_env("EDITROOM_WHISPER_LANGUAGE") {
            config.language = Some(language);
        }
        if let Some(secs) = non_empty_env("EDITROOM_WHISPER_TIMEOUT_SECS")
            && let Ok(value) = secs.parse::<f64>()
            && value.is_finite()
            && value > 0.0
        {
            config.timeout = Duration::from_secs_f64(value);
        }
        if let Some(args) = non_empty_env("EDITROOM_WHISPER_ARGS") {
            config.args = Some(args.split_whitespace().map(str::to_owned).collect());
        }
        config
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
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
        }
    }

    /// The provider configured from `EDITROOM_WHISPER_*`, with the program
    /// auto-detected from `PATH` when not set.
    pub fn discover() -> Self {
        WhisperCli::new(WhisperCliConfig::from_env())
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
        let template = self
            .config
            .args
            .clone()
            .unwrap_or_else(|| preset_args(flavor, self.word_timestamps(request)));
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
        let mut out: Vec<String> = Vec::with_capacity(template.len());
        for token in template {
            if token == "{language}" && language.is_none() {
                // Drop the placeholder and the flag that would have taken it.
                if matches!(out.last().map(String::as_str), Some("-l" | "--language")) {
                    out.pop();
                }
                continue;
            }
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
            out.push(expand_placeholders(&token, &vars));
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
        let Some(resolved) = &self.resolved else {
            return ProviderStatus::unavailable(
                self.name(),
                "no whisper-compatible CLI found on PATH (looked for whisper-cli, whisper-ctranslate2, main, whisper); install whisper.cpp or set EDITROOM_WHISPER_BIN",
            );
        };
        let Some(model) = &self.config.model else {
            return ProviderStatus::unavailable(
                self.name(),
                "no whisper model configured (set EDITROOM_WHISPER_MODEL or WhisperCliConfig::model; models are not bundled)",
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
        let base = std::env::var_os("EDITROOM_ANALYSIS_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let work_dir = base.join("work").join(unique_stamp());
        create_private_dir(&work_dir)
            .map_err(|error| AnalysisError::Io(format!("{}: {error}", work_dir.display())))?;
        let _guard = WorkDirGuard(work_dir.clone());
        let stem = request
            .asset_path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "input".to_owned());
        let output_base = work_dir.join(&stem);
        let args = self.build_args(request, &work_dir, &output_base);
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
    input.push_str(&format!("\nword={}", config.word_timestamps));
    format!("whisper-cli/v1/{:016x}", fnv1a64(input.as_bytes()))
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
            transcript
                .words
                .iter()
                .filter(|word| word.start >= start && word.end <= end)
                .map(|word| word.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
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
    for token in raw {
        let starts_new = token.text.starts_with(char::is_whitespace);
        let trimmed = token.text.trim().to_owned();
        if trimmed.is_empty() {
            continue;
        }
        match current.as_mut() {
            Some(word) if !starts_new => {
                word.text.push_str(&trimmed);
                word.end = word.end.max(token.end);
                if let (Some(prev), Some(next)) = (word.confidence, token.confidence) {
                    word.confidence = Some((prev + next) / 2.0);
                }
            }
            Some(word) if !trimmed.chars().any(char::is_alphanumeric) => {
                word.text.push_str(&trimmed);
                word.end = word.end.max(token.end);
            }
            _ => {
                if let Some(word) = current.take() {
                    words.push(word);
                }
                let seg_lo = seg_start.min(seg_end);
                let seg_hi = seg_end.max(seg_start);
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

/// Environment variable names read by [`WhisperCliConfig::from_env`], for
/// documentation and tests.
pub const WHISPER_ENV_VARS: &[&str] = &[
    "EDITROOM_WHISPER_BIN",
    "EDITROOM_WHISPER_MODEL",
    "EDITROOM_WHISPER_FLAVOR",
    "EDITROOM_WHISPER_LANGUAGE",
    "EDITROOM_WHISPER_TIMEOUT_SECS",
    "EDITROOM_WHISPER_ARGS",
];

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
