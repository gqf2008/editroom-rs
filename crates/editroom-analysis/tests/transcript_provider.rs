//! End-to-end tests of the whisper-compatible CLI provider with fake CLIs:
//! parsing (whisper.cpp JSON with tokens, ctranslate2 JSON with words, SRT
//! and VTT fallbacks), the on-disk cache and its invalidation, timeouts,
//! non-zero exits, and the unavailable/degraded path. No real model is used.
#![cfg(unix)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{call_count, scratch, shell_script};
use editroom_analysis::{
    AnalysisError, CliFlavor, Outcome, Provider, TranscriptRequest, TranscriptStore, WhisperCli,
    WhisperCliConfig, detect_program_in,
};

const WHISPER_CPP_JSON: &str = r#"{
  "result": {"language": "en"},
  "transcription": [
    {
      "offsets": {"from": 0, "to": 1500},
      "timestamps": {"from": "00:00:00,000", "to": "00:00:01,500"},
      "text": " Okay guys, we're on the way.",
      "tokens": [
        {"text": " Okay", "t0": 0, "t1": 30, "p": 0.9},
        {"text": " guys", "t0": 35, "t1": 60, "p": 0.8},
        {"text": " we're", "t0": 70, "t1": 95, "p": 0.9},
        {"text": " on", "t0": 100, "t1": 115, "p": 0.9},
        {"text": " the", "t0": 120, "t1": 135, "p": 0.9},
        {"text": " way", "t0": 140, "t1": 160, "p": 0.9},
        {"text": " __SIZE__", "t0": 150, "t1": 160, "p": 0.9},
        {"text": " __TAG__", "t0": 160, "t1": 170, "p": 0.9},
        {"text": "[_TT_1]", "t0": 0, "t1": 0}
      ]
    }
  ]
}"#;

/// A fake whisper.cpp `whisper-cli`: records every call (args) and writes
/// `WHISPER_CPP_JSON` (with the input's byte size and a tag seeded into it)
/// to the `-of` base, so both parsing and cache invalidation are observable.
fn fake_whisper_cpp(dir: &Path, counter: &Path, tag: &str) -> PathBuf {
    let script = dir.join("fake-whisper-cli");
    let template = WHISPER_CPP_JSON.replace("Okay guys", "Okay guys __SIZE__ __TAG__");
    let body = format!(
        r#"printf '%s\n' "$*" >> "{counter}"
out=""
input=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-of" ]; then out="$a"; fi
  if [ "$prev" = "-f" ]; then input="$a"; fi
  prev="$a"
done
size=$(wc -c < "$input" | tr -d ' ')
printf '%s' '{json}' | sed "s/__SIZE__/$size/g; s/__TAG__/{tag}/g" > "$out.json"
"#,
        counter = counter.display(),
        json = template.replace('\'', "'\\''"),
        tag = tag,
    );
    shell_script(&script, &body)
}

fn whisper_cli(program: &Path, model: &Path) -> WhisperCli {
    WhisperCli::new(WhisperCliConfig {
        program: Some(program.to_path_buf()),
        model: Some(model.to_path_buf()),
        flavor: Some(CliFlavor::WhisperCpp),
        args: None,
        language: None,
        timeout: Duration::from_secs(10),
        word_timestamps: true,
    })
}

#[test]
fn whisper_cpp_json_is_parsed_cached_and_invalidated_on_change() {
    let dir = scratch("transcript-cache");
    let counter = dir.join("calls.txt");
    let script = fake_whisper_cpp(&dir, &counter, "first");
    let model = dir.join("ggml-base.bin");
    std::fs::write(&model, b"not a real model").expect("model file");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"fake media bytes").expect("media file");
    let provider = whisper_cli(&script, &model);
    assert!(provider.available(), "{:?}", provider.status());
    assert_eq!(provider.flavor(), Some(CliFlavor::WhisperCpp));
    let store = TranscriptStore::new(dir.join("cache"));
    let request = TranscriptRequest::new(&media);

    let first = store.transcribe(&provider, &request);
    let Outcome::Ready(transcript) = first else {
        panic!("expected Ready, got {first:?}");
    };
    let words: Vec<&str> = transcript
        .words
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    assert_eq!(words[0], "Okay");
    assert!(
        transcript.text().contains("16"),
        "text: {}",
        transcript.text()
    );
    assert!(transcript.text().contains("first"));
    assert_eq!(transcript.language, "en");
    assert_eq!(transcript.provider, "whisper-cli");
    assert!(!transcript.provider_version.is_empty());
    let args = std::fs::read_to_string(&counter).expect("counter");
    assert!(args.contains("-ojf"), "word timestamps flag: {args}");
    assert!(args.contains("-l auto"), "auto language flag: {args}");
    assert!(args.contains(&media.display().to_string()));
    assert!(args.contains(&model.display().to_string()));
    assert_eq!(call_count(&counter), 1);

    // Same file, same provider: served from the cache, no second call.
    let second = store.transcribe(&provider, &request);
    let Outcome::Ready(again) = second else {
        panic!("expected cached Ready, got {second:?}");
    };
    assert_eq!(again, transcript);
    assert_eq!(call_count(&counter), 1);
    assert!(store.cached(&provider, &request).is_some());

    // The file changes (size and mtime): the cache key changes, the provider
    // runs again and the new transcript reflects the new content.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&media, b"fake media bytes, now longer").expect("media file");
    let third = store.transcribe(&provider, &request);
    let Outcome::Ready(updated) = third else {
        panic!("expected Ready after change, got {third:?}");
    };
    assert_ne!(updated, transcript);
    assert_eq!(call_count(&counter), 2);
    assert!(updated.text().contains("28"), "text: {}", updated.text());
}

#[test]
fn ctranslate2_json_with_words_is_parsed() {
    let dir = scratch("transcript-ctranslate2");
    let counter = dir.join("calls.txt");
    let script = dir.join("whisper-ctranslate2");
    let body = format!(
        r#"printf '%s\n' "$*" >> "{counter}"
outdir=""
input=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--output_dir" ]; then outdir="$a"; fi
  case "$a" in *.mp4|*.wav) input="$a" ;; esac
  prev="$a"
done
base=$(basename "$input")
stem="${{base%.*}}"
printf '%s' '{json}' > "$outdir/$stem.json"
"#,
        counter = counter.display(),
        json = r#"{"language":"en","segments":[{"start":0.0,"end":1.0,"text":" Hello brave world","words":[{"start":0.0,"end":0.5,"word":"Hello","probability":0.9},{"start":0.5,"end":0.7,"word":"brave","probability":0.8},{"start":0.7,"end":1.0,"word":"world","probability":0.95}]}]}"#,
    );
    shell_script(&script, &body);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("talk.wav");
    std::fs::write(&media, b"wav").expect("media");
    let provider = WhisperCli::new(WhisperCliConfig {
        program: Some(script),
        model: Some(model),
        flavor: Some(CliFlavor::CTranslate2),
        args: None,
        language: None,
        timeout: Duration::from_secs(10),
        word_timestamps: true,
    });
    let store = TranscriptStore::new(dir.join("cache"));
    let outcome = store.transcribe(&provider, &TranscriptRequest::new(&media));
    let Outcome::Ready(transcript) = outcome else {
        panic!("expected Ready, got {outcome:?}");
    };
    let words: Vec<&str> = transcript
        .words
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    assert_eq!(words, vec!["Hello", "brave", "world"]);
    assert_eq!(transcript.words[2].confidence, Some(0.95));
    assert_eq!(transcript.segments.len(), 1);
    let args = std::fs::read_to_string(&counter).expect("counter");
    assert!(args.contains("--word_timestamps True"), "args: {args}");
    assert!(
        !args.contains("--language"),
        "no language flag when unset: {args}"
    );
}

#[test]
fn srt_and_vtt_fallbacks_are_parsed() {
    let dir = scratch("transcript-srt-vtt");
    let counter = dir.join("calls.txt");
    let srt_script = dir.join("fake-srt-cli");
    let body = format!(
        r#"printf '%s\n' "$*" >> "{counter}"
out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-of" ]; then out="$a"; fi
  prev="$a"
done
printf '%s' '1
00:00:00,000 --> 00:00:01,000
Hello from subtitles

2
00:00:01,500 --> 00:00:02,500
Second line
' > "$out.srt"
"#,
        counter = counter.display()
    );
    shell_script(&srt_script, &body);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.mov");
    std::fs::write(&media, b"mov").expect("media");
    let provider = whisper_cli(&srt_script, &model);
    let transcript = provider
        .transcribe(&TranscriptRequest::new(&media))
        .expect("srt fallback");
    assert_eq!(transcript.segments.len(), 2);
    assert_eq!(transcript.segments[0].text, "Hello from subtitles");
    assert_eq!(transcript.words[0].text, "Hello");
    assert!(transcript.says("second line", false));
    assert!(call_count(&counter) >= 1);

    let vtt_script = dir.join("fake-vtt-cli");
    let body = r#"out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-of" ]; then out="$a"; fi
  prev="$a"
done
printf '%s' 'WEBVTT

00:00.000 --> 00:01.000
<v Host>Welcome back</v>

00:02.000 --> 00:03.000
to the show
' > "$out.vtt"
"#;
    shell_script(&vtt_script, body);
    let transcript = whisper_cli(&vtt_script, &model)
        .transcribe(&TranscriptRequest::new(&media))
        .expect("vtt fallback");
    assert_eq!(transcript.segments.len(), 2);
    assert_eq!(transcript.segments[0].text, "Welcome back");
    assert!(transcript.says("welcome back to the show", false));
}

#[test]
fn nonzero_exit_captures_stderr_and_fails_without_panicking() {
    let dir = scratch("transcript-failure");
    let script = dir.join("failing-cli");
    shell_script(&script, "echo 'model explosion' >&2\nexit 7");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");
    let provider = whisper_cli(&script, &model);
    let error = provider
        .transcribe(&TranscriptRequest::new(&media))
        .expect_err("non-zero exit must fail");
    match &error {
        AnalysisError::Provider { provider, message } => {
            assert_eq!(provider, "whisper-cli");
            assert!(message.contains('7'), "{message}");
            assert!(message.contains("model explosion"), "{message}");
        }
        other => panic!("expected Provider error, got {other:?}"),
    }
    let store = TranscriptStore::new(dir.join("cache"));
    let outcome = store.transcribe(&provider, &TranscriptRequest::new(&media));
    assert!(outcome.is_failed());
    assert!(outcome.reason().unwrap().contains("model explosion"));
}

#[test]
fn timeout_kills_the_provider() {
    let dir = scratch("transcript-timeout");
    let script = dir.join("slow-cli");
    shell_script(&script, "sleep 10\ntrue");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");
    let provider = WhisperCli::new(WhisperCliConfig {
        program: Some(script),
        model: Some(model),
        flavor: Some(CliFlavor::WhisperCpp),
        args: None,
        language: None,
        timeout: Duration::from_millis(150),
        word_timestamps: true,
    });
    let started = std::time::Instant::now();
    let error = provider
        .transcribe(&TranscriptRequest::new(&media))
        .expect_err("must time out");
    assert!(matches!(error, AnalysisError::Timeout { .. }), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn missing_program_or_model_degrades_to_unavailable() {
    let dir = scratch("transcript-unavailable");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");
    let store = TranscriptStore::new(dir.join("cache"));

    let no_model = WhisperCli::new(WhisperCliConfig {
        program: Some(PathBuf::from("/bin/sh")),
        model: None,
        flavor: Some(CliFlavor::WhisperCpp),
        ..WhisperCliConfig::default()
    });
    let status = no_model.status();
    assert!(!status.available);
    assert!(status.reason.unwrap().contains("no whisper model"));
    let outcome = store.transcribe(&no_model, &TranscriptRequest::new(&media));
    assert!(outcome.is_unavailable());
    assert!(outcome.reason().unwrap().contains("model"));
    assert!(outcome.value().is_none());

    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let missing_program = WhisperCli::new(WhisperCliConfig {
        program: Some(dir.join("does-not-exist")),
        model: Some(model),
        flavor: Some(CliFlavor::WhisperCpp),
        ..WhisperCliConfig::default()
    });
    assert!(
        missing_program
            .status()
            .reason
            .unwrap()
            .contains("not executable")
    );
    let outcome = store.transcribe(&missing_program, &TranscriptRequest::new(&media));
    assert!(outcome.is_unavailable());
    // No panic, and the unavailable outcome converts to an error on request.
    assert!(matches!(
        outcome.into_result(),
        Err(AnalysisError::Unavailable(_))
    ));
}

#[test]
fn exit_zero_without_usable_output_fails_cleanly() {
    let dir = scratch("transcript-bad-output");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");

    let write_out = r#"out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-of" ]; then out="$a"; fi
  prev="$a"
done
"#;

    // Normal exit, no output files at all.
    let empty = dir.join("empty-cli");
    shell_script(&empty, "exit 0");
    let error = whisper_cli(&empty, &model)
        .transcribe(&TranscriptRequest::new(&media))
        .expect_err("no output must fail");
    match &error {
        AnalysisError::Provider { message, .. } => {
            assert!(
                message.contains("produced no transcript output"),
                "{message}"
            );
        }
        other => panic!("expected Provider error, got {other:?}"),
    }

    // Normal exit, malformed JSON.
    let bad_json = dir.join("bad-json-cli");
    shell_script(
        &bad_json,
        &format!("{write_out}printf '%s' '{{not json' > \"$out.json\"\nexit 0"),
    );
    let error = whisper_cli(&bad_json, &model)
        .transcribe(&TranscriptRequest::new(&media))
        .expect_err("bad JSON must fail");
    match &error {
        AnalysisError::Provider { message, .. } => {
            assert!(message.contains("parse errors"), "{message}");
            assert!(message.contains("malformed"), "{message}");
        }
        other => panic!("expected Provider error, got {other:?}"),
    }

    // Normal exit, subtitle file with no cues.
    let bad_srt = dir.join("bad-srt-cli");
    shell_script(
        &bad_srt,
        &format!("{write_out}printf '%s' 'not a subtitle block' > \"$out.srt\"\nexit 0"),
    );
    let error = whisper_cli(&bad_srt, &model)
        .transcribe(&TranscriptRequest::new(&media))
        .expect_err("bad SRT must fail");
    match &error {
        AnalysisError::Provider { message, .. } => {
            assert!(message.contains("SRT has no cues"), "{message}");
        }
        other => panic!("expected Provider error, got {other:?}"),
    }
}

#[test]
fn explicit_program_path_detects_flavour_from_help_and_name() {
    let dir = scratch("transcript-explicit-flavour");
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");

    // A Python openai-whisper binary named `whisper` whose help does not
    // mention whisper.cpp or CTranslate2 must not be treated as whisper.cpp.
    let openai = dir.join("whisper");
    shell_script(
        &openai,
        "if [ \"$1\" = \"--help\" ]; then echo 'usage: whisper [options] audio'; exit 0; fi\nexit 1",
    );
    let cli = WhisperCli::new(WhisperCliConfig {
        program: Some(openai),
        model: Some(model.clone()),
        flavor: None,
        args: None,
        language: None,
        timeout: Duration::from_secs(5),
        word_timestamps: true,
    });
    assert_eq!(cli.flavor(), Some(CliFlavor::OpenAIWhisper));

    // Any file name whose --help mentions whisper.cpp is WhisperCpp.
    let cpp = dir.join("my-transcriber");
    shell_script(
        &cpp,
        "if [ \"$1\" = \"--help\" ]; then echo 'whisper.cpp command line tool'; exit 0; fi\nexit 1",
    );
    let cli = WhisperCli::new(WhisperCliConfig {
        program: Some(cpp),
        model: Some(model.clone()),
        flavor: None,
        args: None,
        language: None,
        timeout: Duration::from_secs(5),
        word_timestamps: true,
    });
    assert_eq!(cli.flavor(), Some(CliFlavor::WhisperCpp));

    // A whisper-cli file name with no usable help falls back to the name.
    let named = dir.join("whisper-cli");
    shell_script(&named, "exit 1");
    let cli = WhisperCli::new(WhisperCliConfig {
        program: Some(named),
        model: Some(model),
        flavor: None,
        args: None,
        language: None,
        timeout: Duration::from_secs(5),
        word_timestamps: true,
    });
    assert_eq!(cli.flavor(), Some(CliFlavor::WhisperCpp));
}

#[test]
fn detection_picks_known_names_and_ignores_unrelated_main() {
    let dir = scratch("transcript-detect");
    let empty = common::fresh_subdir(&dir, "empty");
    assert!(detect_program_in(&[empty]).is_none());

    // An unrelated `main` binary must not be taken for whisper.cpp.
    let unrelated = common::fresh_subdir(&dir, "unrelated");
    shell_script(
        &unrelated.join("main"),
        "echo 'usage: something else'\nexit 0",
    );
    assert!(detect_program_in(&[unrelated]).is_none());

    let cpp = common::fresh_subdir(&dir, "cpp");
    shell_script(
        &cpp.join("whisper-cli"),
        "echo 'whisper.cpp command line tool'\nexit 0",
    );
    let found = detect_program_in(&[cpp]).expect("whisper-cli found");
    assert_eq!(found.1, CliFlavor::WhisperCpp);

    let ct2 = common::fresh_subdir(&dir, "ct2");
    shell_script(
        &ct2.join("whisper-ctranslate2"),
        "echo 'whisper-ctranslate2 using CTranslate2'\nexit 0",
    );
    let found = detect_program_in(&[ct2]).expect("ctranslate2 found");
    assert_eq!(found.1, CliFlavor::CTranslate2);

    let main = common::fresh_subdir(&dir, "main");
    shell_script(&main.join("main"), "echo 'whisper.cpp main'\nexit 0");
    let found = detect_program_in(&[main]).expect("main found");
    assert_eq!(found.1, CliFlavor::WhisperCpp);
}

/// Writes a 16 kHz mono 16-bit PCM WAV holding `samples` zero samples.
fn write_wav(path: &Path, samples: usize) {
    let data_bytes = (samples * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data_bytes as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&(16_000u32 * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    bytes.resize(bytes.len() + data_bytes as usize, 0);
    std::fs::write(path, bytes).expect("write wav");
}

#[test]
fn whisper_cpp_video_input_is_extracted_to_a_wav_before_running_the_cli() {
    let dir = scratch("transcript-extract");
    let counter = dir.join("calls.txt");
    let json = r#"{"transcription":[{"text":"from video","offsets":{"from":0,"to":500}}]}"#;
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"{counter}\"\nout=\"\"; prev=\"\"; input=\"\"\n\
         for a in \"$@\"; do\n\
           if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n\
           if [ \"$prev\" = \"-f\" ]; then input=\"$a\"; fi\n\
           prev=\"$a\"\n\
         done\n\
         printf '%s' '{json}' > \"$out.json\"\n",
        counter = counter.display(),
    );
    let script = shell_script(&dir.join("fake-whisper-cli"), &body);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");

    // A real WAV payload under a video-container extension: FFmpeg probes it
    // as audio, so the provider must hand whisper.cpp an extracted WAV.
    let media = dir.join("clip.mov");
    write_wav(&media, 8000);
    let provider = whisper_cli(&script, &model);
    let outcome = TranscriptStore::new(dir.join("cache"))
        .transcribe(&provider, &TranscriptRequest::new(&media));
    let Outcome::Ready(transcript) = outcome else {
        panic!("expected Ready, got {outcome:?}");
    };
    assert!(transcript.text().contains("from video"));
    let call = std::fs::read_to_string(&counter).expect("calls");
    let line = call.lines().next().expect("one call");
    let args: Vec<&str> = line.split_whitespace().collect();
    let input_at = args.iter().position(|arg| *arg == "-f").expect("-f");
    let handed = args[input_at + 1];
    assert!(
        handed.ends_with("/audio.wav"),
        "the CLI must get the extracted WAV, got {handed}"
    );
    assert_ne!(handed, media.display().to_string());

    // A native audio extension is passed through untouched.
    let counter2 = dir.join("calls-native.txt");
    let body2 = body.replace(
        &counter.display().to_string(),
        &counter2.display().to_string(),
    );
    let script2 = shell_script(&dir.join("fake-whisper-native"), &body2);
    let wav = dir.join("speech.wav");
    write_wav(&wav, 8000);
    let provider = whisper_cli(&script2, &model);
    let outcome = TranscriptStore::new(dir.join("cache-native"))
        .transcribe(&provider, &TranscriptRequest::new(&wav));
    assert!(matches!(outcome, Outcome::Ready(_)), "{outcome:?}");
    let call = std::fs::read_to_string(&counter2).expect("calls");
    assert!(
        call.contains(&format!("-f {}", wav.display())),
        "native wav is passed through: {call}"
    );
}
