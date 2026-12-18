//! The configuration loader behind the providers (`AnalysisConfig`): the
//! settings-file switches are the only way to turn a provider off, a switch
//! that is off makes the provider unavailable with a reason naming the key
//! (and never starts the tool), path and command values flow into the
//! providers, and the environment is a fallback for those values only.
#![cfg(unix)]
#![allow(clippy::field_reassign_with_default)]

mod common;

use std::path::PathBuf;
use std::process::Command;

use common::{call_count, scratch, shell_script};
use editroom_analysis::config::{
    CACHE_ENV_VARS, SETTINGS_TAGGER_ARGS, SETTINGS_TAGGER_CMD, SETTINGS_TAGGER_ENABLED,
    SETTINGS_TAGGER_URL, SETTINGS_WHISPER_BIN, SETTINGS_WHISPER_ENABLED, SETTINGS_WHISPER_MODEL,
    TAGGER_ENV_VARS, WHISPER_ENV_VARS,
};
use editroom_analysis::{
    AnalysisConfig, AssetTags, ExternalCmdTagger, Outcome, Provider, SearchEntry, SearchIndex,
    SearchOptions, Tag, TagKind, TagRequest, TagStore, Tagger, TranscriptStore, WhisperCli,
};

const TAGS_JSON: &str = r#"{"tags":[{"name":"beach","confidence":0.8,"kind":"scene"}]}"#;

fn fake_whisper(dir: &std::path::Path, counter: &std::path::Path) -> PathBuf {
    // The script writes the JSON next to the `-of` base it is given.
    let json = r#"{"transcription":[{"text":"hello there","offsets":{"from":0,"to":1500}}]}"#;
    let body = format!(
        "printf 'called\\n' >> \"{counter}\"\nwhile [ $# -gt 0 ]; do if [ \"$1\" = -of ]; then shift; printf '%s' '{json}' > \"$1.json\"; fi; shift; done\n",
        counter = counter.display(),
    );
    shell_script(&dir.join("fake-whisper-cli"), &body)
}

fn fake_tagger(dir: &std::path::Path, counter: &std::path::Path) -> PathBuf {
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"{}\"\nprintf '%s' '{}'\n",
        counter.display(),
        TAGS_JSON
    );
    shell_script(&dir.join("fake-tagger"), &body)
}

#[test]
fn a_disabled_whisper_switch_never_starts_the_cli() {
    let dir = scratch("config-whisper-disabled");
    let counter = dir.join("whisper-calls.txt");
    let program = fake_whisper(&dir, &counter);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");

    let mut config = AnalysisConfig::default();
    config.whisper_enabled = false;
    config.whisper_bin = Some(program);
    config.whisper_model = Some(model);
    // The flavour is given, so the enabled provider below does not even run
    // the `--help` probe: exactly one CLI start means one transcription.
    config.whisper_flavor = Some(editroom_analysis::CliFlavor::WhisperCpp);
    let provider = WhisperCli::from_config(&config);
    let status = provider.status();
    assert!(!status.available);
    let reason = status.reason.expect("reason");
    assert!(reason.contains(SETTINGS_WHISPER_ENABLED), "{reason}");
    assert!(reason.contains("settings file"), "{reason}");

    let outcome = TranscriptStore::new(dir.join("cache")).transcribe(
        &provider,
        &editroom_analysis::TranscriptRequest::new(&media),
    );
    assert!(
        matches!(outcome, Outcome::Unavailable { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        call_count(&counter),
        0,
        "a disabled provider must not run its CLI"
    );

    // The same values with the switch on resolve and run the CLI.
    let mut on = config.clone();
    on.whisper_enabled = true;
    let provider = WhisperCli::from_config(&on);
    assert!(provider.available(), "{:?}", provider.status());
    let outcome = TranscriptStore::new(dir.join("cache-on")).transcribe(
        &provider,
        &editroom_analysis::TranscriptRequest::new(&media),
    );
    assert!(matches!(outcome, Outcome::Ready(_)), "{outcome:?}");
    assert_eq!(call_count(&counter), 1);
}

#[test]
fn unavailable_reasons_name_the_settings_key_and_the_fallback() {
    // Nothing configured: the reasons tell the user where to configure.
    let none = AnalysisConfig::default();
    let whisper = WhisperCli::from_config(&none).status();
    assert!(!whisper.available);
    let reason = whisper.reason.expect("reason");
    assert!(reason.contains(SETTINGS_WHISPER_BIN), "{reason}");
    assert!(reason.contains("EDITROOM_WHISPER_BIN"), "{reason}");

    // A CLI but no model.
    let dir = scratch("config-reasons");
    let counter = dir.join("whisper-calls.txt");
    let mut config = AnalysisConfig::default();
    config.whisper_bin = Some(fake_whisper(&dir, &counter));
    let whisper = WhisperCli::from_config(&config).status();
    assert!(!whisper.available);
    let reason = whisper.reason.expect("reason");
    assert!(reason.contains("no whisper model configured"), "{reason}");
    assert!(reason.contains(SETTINGS_WHISPER_MODEL), "{reason}");

    // No tagger at all (searching only an empty folder).
    let empty = common::fresh_subdir(&dir, "empty");
    let tagger =
        ExternalCmdTagger::from_config_in(&AnalysisConfig::default(), std::slice::from_ref(&empty));
    let status = tagger.status();
    assert!(!status.available);
    let reason = status.reason.expect("reason");
    assert!(reason.contains("no local tagger"), "{reason}");
    assert!(reason.contains(SETTINGS_TAGGER_CMD), "{reason}");
    assert!(reason.contains(SETTINGS_TAGGER_URL), "{reason}");

    // A tagger command that does not exist.
    let mut config = AnalysisConfig::default();
    config.tagger_cmd = Some(dir.join("missing-tagger"));
    let status = ExternalCmdTagger::from_config_in(&config, &[empty]).status();
    assert!(!status.available);
    let reason = status.reason.expect("reason");
    assert!(reason.contains("missing-tagger"), "{reason}");
    assert!(reason.contains(SETTINGS_TAGGER_CMD), "{reason}");
}

#[test]
fn a_disabled_tagger_switch_degrades_search_and_skips_a_tagger_on_path() {
    let dir = scratch("config-tagger-disabled");
    let counter = dir.join("tagger-calls.txt");
    let on_path = common::fresh_subdir(&dir, "bin");
    shell_script(&on_path.join("editroom-tagger"), "exit 0");
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");

    let mut config = AnalysisConfig::default();
    config.tagger_enabled = false;
    let tagger = ExternalCmdTagger::from_config_in(&config, std::slice::from_ref(&on_path));
    let status = tagger.status();
    assert!(!status.available);
    let reason = status.reason.expect("reason");
    assert!(reason.contains(SETTINGS_TAGGER_ENABLED), "{reason}");
    assert!(matches!(
        TagStore::new(dir.join("cache"))
            .tag(&tagger, &TagRequest::new(&media).duration(2.0).frames(2)),
        Outcome::Unavailable { .. }
    ));
    assert_eq!(call_count(&counter), 0);

    let entry = SearchEntry {
        asset_id: "a1".to_owned(),
        path: media.clone(),
        name: "beach holiday".to_owned(),
        duration: 2.0,
        tags: Some(AssetTags::new(
            vec![Tag {
                name: "beach".to_owned(),
                confidence: 0.9,
                times: vec![],
                kind: TagKind::Scene,
                source: String::new(),
            }],
            "test",
            "v1",
        )),
        transcript: None,
        metadata_keywords: Vec::new(),
    };
    let index = SearchIndex::new(vec![entry], tagger.status());
    let response = index.query("beach", &SearchOptions::default());
    assert!(response.degraded);
    assert!(
        response
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains(SETTINGS_TAGGER_ENABLED)),
        "{:?}",
        response.reason
    );
    assert!(!response.searched_tags);
    // Still found through the file name, flagged degraded.
    assert_eq!(response.results.len(), 1);
    assert!(response.results[0].filename_match);
    assert!(response.results[0].degraded);
    assert!(response.results[0].tag_matches.is_empty());

    // Switch on: the same folder's editroom-tagger is used.
    let mut on = config.clone();
    on.tagger_enabled = true;
    let tagger = ExternalCmdTagger::from_config_in(&on, &[on_path]);
    assert!(tagger.available(), "{:?}", tagger.status());
    let index = SearchIndex::new(index.entries().to_vec(), tagger.status());
    let response = index.query("beach", &SearchOptions::default());
    assert!(!response.degraded);
    assert!(response.searched_tags);
    assert_eq!(response.results[0].tag_matches.len(), 1);
}

#[test]
fn settings_values_flow_into_the_tagger_command_and_args() {
    let dir = scratch("config-tagger-values");
    let counter = dir.join("tagger-calls.txt");
    let program = fake_tagger(&dir, &counter);
    let media = dir.join("clip.mp4");
    std::fs::write(&media, b"media").expect("media");

    let mut config = AnalysisConfig::default();
    config.tagger_cmd = Some(program);
    config.tagger_args = Some(vec![
        "--input".to_owned(),
        "{input}".to_owned(),
        "--out-json".to_owned(),
    ]);
    let tagger = config.tagger();
    assert!(tagger.available(), "{:?}", tagger.status());
    let tags = TagStore::new(dir.join("cache"))
        .tag(&tagger, &TagRequest::new(&media).duration(4.0).frames(2))
        .value()
        .cloned()
        .expect("tags");
    assert!(tags.shows("beach", false));
    let args = std::fs::read_to_string(&counter).expect("calls");
    let expected = format!("--input {} --out-json", media.display());
    assert_eq!(args.trim(), expected);

    // Settings win over a tagger on PATH, and the HTTP endpoint wins over PATH too.
    let on_path = common::fresh_subdir(&dir, "bin");
    shell_script(&on_path.join("editroom-tagger"), "exit 0");
    let mut http = AnalysisConfig::default();
    http.tagger_url = Some("http://127.0.0.1:18080/tag".to_owned());
    let status = ExternalCmdTagger::from_config_in(&http, std::slice::from_ref(&on_path)).status();
    assert!(status.available, "{status:?}");
    assert!(
        status.provider.starts_with("http-tagger("),
        "{}",
        status.provider
    );
    let path_only = ExternalCmdTagger::from_config_in(&AnalysisConfig::default(), &[on_path]);
    assert!(matches!(
        path_only.backend(),
        Some(editroom_analysis::TaggerBackend::Command { .. })
    ));
}

#[test]
fn the_environment_is_only_a_fallback_for_paths_and_commands() {
    const CHILD: &str = "EDITROOM_ANALYSIS_TEST_ENV_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // Parent: re-run this very test in a child process that carries the
        // environment, so no test mutates the shared process environment.
        let exe = std::env::current_exe().expect("test binary");
        let status = Command::new(exe)
            .args([
                "the_environment_is_only_a_fallback",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("EDITROOM_WHISPER_BIN", "/env/whisper-cli")
            .env("EDITROOM_WHISPER_MODEL", "/env/model.bin")
            .env("EDITROOM_WHISPER_FLAVOR", "whisper-cpp")
            .env("EDITROOM_WHISPER_LANGUAGE", "en")
            .env("EDITROOM_WHISPER_TIMEOUT_SECS", "9")
            .env("EDITROOM_WHISPER_ARGS", "-m {model} -f {input}")
            .env("EDITROOM_TAGGER_CMD", "/env/editroom-tagger")
            .env("EDITROOM_TAGGER_ARGS", "--input {input}")
            .env("EDITROOM_TAGGER_URL", "http://127.0.0.1:18080/tag")
            .env("EDITROOM_ANALYSIS_CACHE", "/env/cache")
            .env("EDITROOM_WHISPER_ENABLED", "0")
            .env("EDITROOM_TAGGER_ENABLED", "false")
            .status()
            .expect("child test process");
        assert!(status.success(), "child test failed: {status}");
        return;
    }

    let config = AnalysisConfig::load();
    assert_eq!(config.whisper_bin, Some(PathBuf::from("/env/whisper-cli")));
    assert_eq!(config.whisper_model, Some(PathBuf::from("/env/model.bin")));
    assert_eq!(config.whisper_language.as_deref(), Some("en"));
    assert_eq!(config.whisper_timeout, std::time::Duration::from_secs(9));
    assert_eq!(
        config.whisper_args,
        Some(vec![
            "-m".to_owned(),
            "{model}".to_owned(),
            "-f".to_owned(),
            "{input}".to_owned()
        ])
    );
    assert_eq!(
        config.tagger_cmd,
        Some(PathBuf::from("/env/editroom-tagger"))
    );
    assert_eq!(
        config.tagger_args,
        Some(vec!["--input".to_owned(), "{input}".to_owned()])
    );
    assert_eq!(config.cache_dir, Some(PathBuf::from("/env/cache")));
    assert_eq!(
        editroom_analysis::default_cache_dir(),
        PathBuf::from("/env/cache")
    );
    // Enabled switches ignore the environment entirely.
    assert!(config.whisper_enabled);
    assert!(config.tagger_enabled);
    for name in WHISPER_ENV_VARS
        .iter()
        .chain(TAGGER_ENV_VARS)
        .chain(CACHE_ENV_VARS)
    {
        assert!(!name.ends_with("ENABLED"), "{name}");
    }
    // The tagger command wins over the URL; the whisper flavour is parsed.
    let tagger = config.tagger();
    assert!(matches!(
        tagger.backend(),
        Some(editroom_analysis::TaggerBackend::Command { .. })
    ));
    let cli = config.whisper_cli_config();
    assert_eq!(cli.flavor, Some(editroom_analysis::CliFlavor::WhisperCpp));
    assert_eq!(
        cli.program.as_deref(),
        Some(std::path::Path::new("/env/whisper-cli"))
    );

    // Settings-file keys exist for every path/command value, so nothing can
    // only be configured through the environment.
    for key in [
        SETTINGS_WHISPER_BIN,
        SETTINGS_WHISPER_MODEL,
        SETTINGS_TAGGER_CMD,
        SETTINGS_TAGGER_ARGS,
        SETTINGS_TAGGER_URL,
    ] {
        assert!(key.starts_with("analysis."), "{key}");
    }
}

#[test]
fn extra_args_without_placeholders_append_to_the_defaults() {
    let dir = scratch("config-extra-args");
    let media = dir.join("clip.wav");
    std::fs::write(&media, b"media").expect("media");

    // Tagger: `analysis.taggerArgs` without a placeholder is appended after
    // the default template (`DEFAULT_TAGGER_ARGS`).
    let counter = dir.join("tagger-calls.txt");
    let program = fake_tagger(&dir, &counter);
    let mut config = AnalysisConfig::default();
    config.tagger_cmd = Some(program);
    config.tagger_args = Some(vec!["--top".to_owned(), "5".to_owned()]);
    let tagger = ExternalCmdTagger::from_config_in(&config, &[]);
    assert!(tagger.available(), "{:?}", tagger.status());
    let tags = TagStore::new(dir.join("cache-tags"))
        .tag(&tagger, &TagRequest::new(&media).duration(2.0).frames(1))
        .value()
        .cloned()
        .expect("tags");
    assert!(tags.shows("beach", false));
    let recorded = std::fs::read_to_string(&counter).expect("tagger calls");
    assert!(
        recorded
            .trim()
            .starts_with(&format!("--input {}", media.display())),
        "{recorded}"
    );
    assert!(recorded.trim().ends_with("--top 5"), "{recorded}");
    assert!(recorded.contains("--duration 2.000"), "{recorded}");
    assert!(recorded.contains("--frames 1"), "{recorded}");

    // `{model}` is not a tagger placeholder: a taggerArgs list containing it
    // must keep the default template and append the extra arguments instead
    // of replacing the template.
    let counter_model = dir.join("tagger-calls-model.txt");
    let program_model = fake_tagger(&dir, &counter_model);
    let mut config = AnalysisConfig::default();
    config.tagger_cmd = Some(program_model);
    config.tagger_args = Some(vec!["--model".to_owned(), "{model}".to_owned()]);
    let tagger = ExternalCmdTagger::from_config_in(&config, &[]);
    assert!(tagger.available(), "{:?}", tagger.status());
    let _ = TagStore::new(dir.join("cache-tags-model"))
        .tag(&tagger, &TagRequest::new(&media).duration(2.0).frames(1))
        .value()
        .cloned()
        .expect("tags");
    let recorded = std::fs::read_to_string(&counter_model).expect("tagger calls");
    assert!(
        recorded
            .trim()
            .starts_with(&format!("--input {}", media.display())),
        "{recorded}"
    );
    assert!(recorded.trim().ends_with("--model {model}"), "{recorded}");

    // Whisper: `analysis.whisperArgs` without a placeholder keeps the preset
    // (`-m`, `-f`, `-of`, `-ojf`) and appends the extra flags after it.
    let whisper_counter = dir.join("whisper-calls.txt");
    let body = r#"printf '%s
' "$*" >> "__COUNTER__"
out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-of" ]; then out="$a"; fi
  prev="$a"
done
printf '%s' '{"transcription":[{"text":"hello there","offsets":{"from":0,"to":1500}}]}' > "$out.json"
"#
    .replace("__COUNTER__", &whisper_counter.display().to_string());
    let whisper_bin = shell_script(&dir.join("rec-whisper-cli"), &body);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let mut config = AnalysisConfig::default();
    config.whisper_bin = Some(whisper_bin);
    config.whisper_model = Some(model.clone());
    config.whisper_flavor = Some(editroom_analysis::CliFlavor::WhisperCpp);
    config.whisper_args = Some(vec!["-t".to_owned(), "4".to_owned(), "-ng".to_owned()]);
    let provider = config.whisper_cli();
    assert!(provider.available(), "{:?}", provider.status());
    let outcome = TranscriptStore::new(dir.join("cache-whisper")).transcribe(
        &provider,
        &editroom_analysis::TranscriptRequest::new(&media),
    );
    assert!(matches!(outcome, Outcome::Ready(_)), "{outcome:?}");
    let args = std::fs::read_to_string(&whisper_counter).expect("whisper calls");
    let line = args.lines().next().unwrap_or_default();
    assert!(line.contains("-ojf"), "{line}");
    assert!(line.contains(&format!("-m {}", model.display())), "{line}");
    assert!(line.contains(&format!("-f {}", media.display())), "{line}");
    assert!(line.ends_with("-t 4 -ng"), "{line}");
}

#[test]
fn settings_file_timeout_and_missing_model_reach_the_provider() {
    let dir = scratch("config-settings-timeout");
    let counter = dir.join("slow-calls.txt");
    let slow = shell_script(
        &dir.join("slow-whisper-cli"),
        &format!(
            "printf 'called\\n' >> \"{}\"\nsleep 10\n",
            counter.display()
        ),
    );
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let media = dir.join("clip.wav");
    std::fs::write(&media, b"media").expect("media");
    let settings_path = dir.join("settings.json");
    let write_settings = |model_path: &str, timeout: f64| {
        std::fs::write(
            &settings_path,
            format!(
                "{{\"analysis.whisperBin\": \"{}\", \"analysis.whisperModel\": \"{}\", \
                  \"analysis.whisperFlavor\": \"whisper-cpp\", \
                  \"analysis.whisperTimeoutSecs\": {timeout}, \
                  \"analysis.cacheDir\": \"{}\"}}",
                slow.display(),
                model_path,
                dir.join("cache").display()
            ),
        )
        .expect("settings");
    };

    // `analysis.whisperTimeoutSecs` from the settings file kills the CLI.
    // The timeout leaves enough room for the shell to reach its first line
    // (`printf` into the counter) before the process group is killed.
    write_settings(&model.display().to_string(), 0.8);
    let settings = editroom_settings::Settings::load_from(&settings_path);
    let config = AnalysisConfig::from_settings(&settings);
    assert!(config.whisper_timeout >= std::time::Duration::from_millis(500));
    assert!(config.whisper_timeout <= std::time::Duration::from_millis(1000));
    let provider = config.whisper_cli();
    assert!(provider.available(), "{:?}", provider.status());
    let started = std::time::Instant::now();
    let outcome = TranscriptStore::new(dir.join("cache")).transcribe(
        &provider,
        &editroom_analysis::TranscriptRequest::new(&media),
    );
    assert!(outcome.is_failed(), "{outcome:?}");
    let reason = outcome.reason().unwrap_or_default();
    assert!(reason.contains("timed out"), "{reason}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(3),
        "timeout must kill the child promptly"
    );

    // A missing model path in the settings file makes the provider
    // unavailable with the path in the reason (never starts the CLI).
    let missing = dir.join("missing.bin");
    write_settings(&missing.display().to_string(), 0.8);
    let settings = editroom_settings::Settings::load_from(&settings_path);
    let config = AnalysisConfig::from_settings(&settings);
    let cli = config.whisper_cli();
    let status = cli.status();
    assert!(!status.available);
    let reason = status.reason.clone().unwrap_or_default();
    assert!(reason.contains("model file not found"), "{reason}");
    assert!(reason.contains("missing.bin"), "{reason}");
    let outcome = TranscriptStore::new(dir.join("cache-2"))
        .transcribe(&cli, &editroom_analysis::TranscriptRequest::new(&media));
    assert!(outcome.is_unavailable(), "{outcome:?}");
    assert_eq!(
        call_count(&counter),
        1,
        "only the first run started the CLI"
    );
}
