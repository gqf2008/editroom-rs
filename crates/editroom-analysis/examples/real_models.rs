//! Real-model run of the analysis stack: transcribes media files through the
//! configured whisper CLI (and its real model), tags them through the
//! configured local tagger (a real CLIP wrapper), then searches both. Prints
//! `REAL_ANALYSIS ...` lines on stdout and, with `--json`, a machine-readable
//! summary for `docs/evidence/p2/wave3-analysis/`.
//!
//! Paths come from the command line (or, when omitted, from
//! `AnalysisConfig::load`: settings file first, `EDITROOM_*` fallback); the
//! cache directory is the configured one (`analysis.cacheDir`, fallback
//! `EDITROOM_ANALYSIS_CACHE`, else the platform cache directory). Every
//! transcript and tag call is timed twice: cold (the cache entry is removed
//! first) and warm (the cache hit). Files named `<stem>.ref.txt` next to a
//! media file hold its reference text; the word error rate (Latin scripts)
//! and character error rate (CJK) against it are reported.
//!
//! With nothing configured the same run prints `available=false` with the
//! reasons and `degraded=true` searches — the degradation path, measured on
//! the same binary.

use std::path::{Path, PathBuf};
use std::time::Instant;

use editroom_analysis::{
    AnalysisConfig, AssetTags, CliFlavor, ExternalCmdTagger, MatchSource, Outcome, Provider,
    SearchEntry, SearchIndex, SearchOptions, TagRequest, TagStore, Tagger, Transcript,
    TranscriptRequest, TranscriptStore, WhisperCli, default_cache_dir,
};
use serde_json::{Value, json};

struct Options {
    label: String,
    whisper_bin: Option<PathBuf>,
    model: Option<PathBuf>,
    language: Option<String>,
    tagger_cmd: Option<PathBuf>,
    tagger_args: Option<Vec<String>>,
    tagger_url: Option<String>,
    whisper_args: Option<Vec<String>>,
    frames: usize,
    probe_words: Vec<String>,
    queries: Vec<String>,
    json: Option<PathBuf>,
    skip_tags: bool,
    skip_transcripts: bool,
    media: Vec<PathBuf>,
}

fn parse_options() -> Options {
    let mut options = Options {
        label: String::from("run"),
        whisper_bin: None,
        model: None,
        language: None,
        tagger_cmd: None,
        tagger_args: None,
        tagger_url: None,
        whisper_args: None,
        frames: 6,
        probe_words: Vec::new(),
        queries: Vec::new(),
        json: None,
        skip_tags: false,
        skip_transcripts: false,
        media: Vec::new(),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    let next = |index: &mut usize, name: &str| -> String {
        let value = args.get(*index + 1).cloned().unwrap_or_default();
        if value.is_empty() {
            eprintln!("real_models: {name} needs a value");
            std::process::exit(2);
        }
        *index += 2;
        value
    };
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--label" => options.label = next(&mut index, arg),
            "--whisper-bin" => options.whisper_bin = Some(PathBuf::from(next(&mut index, arg))),
            "--model" => options.model = Some(PathBuf::from(next(&mut index, arg))),
            "--language" => options.language = Some(next(&mut index, arg)),
            "--tagger-cmd" => options.tagger_cmd = Some(PathBuf::from(next(&mut index, arg))),
            "--tagger-url" => options.tagger_url = Some(next(&mut index, arg)),
            "--tagger-args" => {
                options.tagger_args = Some(
                    next(&mut index, arg)
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect(),
                );
            }
            "--whisper-args" => {
                options.whisper_args = Some(
                    next(&mut index, arg)
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect(),
                );
            }
            "--frames" => {
                options.frames = next(&mut index, arg).parse().unwrap_or(options.frames);
            }
            "--probe-word" => options.probe_words.push(next(&mut index, arg)),
            "--query" => options.queries.push(next(&mut index, arg)),
            "--json" => options.json = Some(PathBuf::from(next(&mut index, arg))),
            "--no-tags" => {
                options.skip_tags = true;
                index += 1;
            }
            "--no-transcripts" => {
                options.skip_transcripts = true;
                index += 1;
            }
            "--help" | "-h" => {
                eprintln!(
                    "real_models [--label L] [--whisper-bin P] [--model P] [--language C] \
                     [--tagger-cmd P | --tagger-url U] [--tagger-args T] [--whisper-args A] [--frames N] \
                     [--probe-word W]... [--query Q]... [--json OUT] [--no-tags] \
                     [--no-transcripts] <media>..."
                );
                std::process::exit(0);
            }
            other if other.starts_with("--") => {
                eprintln!("real_models: unknown argument {other}");
                std::process::exit(2);
            }
            path => {
                options.media.push(PathBuf::from(path));
                index += 1;
            }
        }
    }
    options
}

fn main() {
    let options = parse_options();
    if options.media.is_empty() {
        eprintln!("real_models: no media files given");
        std::process::exit(2);
    }

    // Command-line values override the loaded configuration; whatever is not
    // given still comes from AnalysisConfig::load (settings file first).
    let mut config = AnalysisConfig::load();
    config.whisper_bin = options.whisper_bin.clone().or(config.whisper_bin);
    config.whisper_model = options.model.clone().or(config.whisper_model);
    config.whisper_language = options.language.clone().or(config.whisper_language);
    config.whisper_flavor = config.whisper_flavor.or_else(|| {
        // Only a program named like whisper.cpp's CLI is assumed to be
        // whisper.cpp; a wrapper script is probed through `--help`.
        config
            .whisper_bin
            .as_ref()
            .and_then(|bin| {
                bin.file_name()
                    .map(|n| n.to_string_lossy().contains("whisper-cli"))
            })
            .unwrap_or(false)
            .then_some(CliFlavor::WhisperCpp)
    });
    config.tagger_cmd = options.tagger_cmd.clone().or(config.tagger_cmd);
    config.tagger_url = options.tagger_url.clone().or(config.tagger_url);
    if options.tagger_args.is_some() {
        config.tagger_args = options.tagger_args.clone();
    }
    if options.whisper_args.is_some() {
        config.whisper_args = options.whisper_args.clone();
    }
    if options.skip_tags {
        config.tagger_enabled = false;
    }

    let cache_dir = default_cache_dir();
    let whisper = if options.skip_transcripts {
        WhisperCli::from_config(&AnalysisConfig::default())
    } else {
        WhisperCli::from_config(&config)
    };
    let tagger = ExternalCmdTagger::from_config(&config);
    let whisper_status = whisper.status();
    let tagger_status = tagger.status();

    let mut summary = json!({
        "label": options.label,
        "started": now_iso8601(),
        "host": host_facts(),
        "cache_dir": cache_dir.display().to_string(),
        "whisper": {
            "status": serde_json::to_value(&whisper_status).unwrap_or(Value::Null),
            "program": whisper.program().map(|p| p.display().to_string()),
            "flavor": whisper.flavor().map(|f| f.as_str()),
            "model": config.whisper_model.as_ref().map(|m| m.display().to_string()),
            "language": config.whisper_language,
        },
        "tagger": {
            "status": serde_json::to_value(&tagger_status).unwrap_or(Value::Null),
            "backend": format!("{:?}", tagger.backend()),
        },
        "frames": options.frames,
        "items": [],
        "search": Value::Null,
    });

    println!("REAL_ANALYSIS host {}", host_line(&summary["host"]));
    println!(
        "REAL_ANALYSIS whisper available={} flavor={:?} program={:?} model={:?} reason={:?}",
        whisper_status.available,
        whisper.flavor(),
        whisper.program(),
        config.whisper_model,
        whisper_status.reason
    );
    println!(
        "REAL_ANALYSIS tagger available={} provider={} reason={:?}",
        tagger_status.available, tagger_status.provider, tagger_status.reason
    );
    println!("REAL_ANALYSIS cache dir={}", cache_dir.display());

    let transcript_store = TranscriptStore::new(&cache_dir);
    let tag_store = TagStore::new(&cache_dir);
    let mut entries: Vec<SearchEntry> = Vec::new();
    let mut items: Vec<Value> = Vec::new();

    for path in &options.media {
        let item = run_item(
            &options,
            path,
            &whisper,
            &whisper_status,
            &tagger,
            &tagger_status,
            &transcript_store,
            &tag_store,
        );
        items.push(item.json.clone());
        entries.push(SearchEntry {
            asset_id: path.display().to_string(),
            path: path.clone(),
            name: item.name.clone(),
            duration: item.duration_s,
            tags: item.tags_value.clone(),
            transcript: item.transcript_value.clone(),
            metadata_keywords: item.metadata_keywords.clone(),
        });
    }
    summary["items"] = Value::Array(items);

    let index = SearchIndex::new(entries, tagger_status.clone());
    let queries: Vec<String> = if options.queries.is_empty() {
        vec![
            "snow".to_owned(),
            "beach".to_owned(),
            "city".to_owned(),
            "people".to_owned(),
            "red".to_owned(),
        ]
    } else {
        options.queries.clone()
    };
    let mut query_values = Vec::new();
    let query_options = SearchOptions::default();
    println!(
        "REAL_ANALYSIS search index entries={} degraded={} reason={:?}",
        index.len(),
        index.degraded(),
        index.tagger_status().reason
    );
    for query in &queries {
        let response = index.query(query, &query_options);
        let hits: Vec<String> = response
            .results
            .iter()
            .map(|hit| {
                let mut parts = format!("{:.1}", hit.score);
                if !hit.tag_matches.is_empty() {
                    parts.push_str(" tags:");
                    parts.push_str(
                        &hit.tag_matches
                            .iter()
                            .map(|m| format!("{}({:.2})", m.name, m.confidence))
                            .collect::<Vec<_>>()
                            .join(","),
                    );
                }
                if !hit.transcript_hits.is_empty() {
                    parts.push_str(&format!(" transcript x{}", hit.transcript_hits.len()));
                }
                if hit.filename_match {
                    parts.push_str(" filename");
                }
                if hit.metadata_match {
                    parts.push_str(" metadata");
                }
                format!(
                    "{} [{}]",
                    hit.path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    parts
                )
            })
            .collect();
        println!(
            "REAL_ANALYSIS search query={:?} degraded={} hits={} {}",
            query,
            response.degraded,
            response.results.len(),
            hits.join(" | ")
        );
        query_values.push(json!({
            "query": query,
            "degraded": response.degraded,
            "reason": response.reason,
            "searched_tags": response.searched_tags,
            "searched_transcript": response.searched_transcript,
            "searched_metadata": response.searched_metadata,
            "results": response.results.iter().map(|hit| json!({
                "name": hit.path.file_name().map(|n| n.to_string_lossy().into_owned()),
                "path": hit.path,
                "score": hit.score,
                "sources": hit.sources.iter().map(source_name).collect::<Vec<_>>(),
                "tag_matches": hit.tag_matches.iter().map(|m| json!({
                    "name": m.name, "confidence": m.confidence, "times": m.times })).collect::<Vec<_>>(),
                "transcript_hits": hit.transcript_hits.iter().map(|h| json!({
                    "start": h.start, "end": h.end, "context": h.context })).collect::<Vec<_>>(),
                "filename_match": hit.filename_match,
                "metadata_match": hit.metadata_match,
                "degraded": hit.degraded,
            })).collect::<Vec<_>>(),
        }));
    }
    summary["search"] = json!({
        "degraded": index.degraded(),
        "reason": index.tagger_status().reason,
        "tagger_status": serde_json::to_value(index.tagger_status()).unwrap_or(Value::Null),
        "queries": query_values,
    });

    if let Some(out) = &options.json {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        match serde_json::to_string_pretty(&summary) {
            Ok(text) => {
                if let Err(error) = std::fs::write(out, text) {
                    eprintln!("real_models: could not write {}: {error}", out.display());
                    std::process::exit(1);
                }
                println!("REAL_ANALYSIS summary json={}", out.display());
            }
            Err(error) => {
                eprintln!("real_models: could not serialise the summary: {error}");
                std::process::exit(1);
            }
        }
    }
}

/// One media file's results: what the search index needs, plus the JSON
/// written to the summary.
#[derive(Default)]
struct Item {
    name: String,
    duration_s: f64,
    duration_known: bool,
    metadata_keywords: Vec<String>,
    tags_value: Option<AssetTags>,
    transcript_value: Option<Transcript>,
    json: Value,
}

impl Item {
    fn to_json(&self, path: &Path, transcript: Value, tags: Value) -> Value {
        json!({
            "path": path,
            "name": self.name,
            "duration_s": self.duration_known.then_some(self.duration_s),
            "bytes": std::fs::metadata(path).map(|m| m.len()).ok(),
            "metadata_keywords": self.metadata_keywords,
            "transcript": transcript,
            "tags": tags,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn run_item(
    options: &Options,
    path: &Path,
    whisper: &WhisperCli,
    whisper_status: &editroom_analysis::ProviderStatus,
    tagger: &ExternalCmdTagger,
    tagger_status: &editroom_analysis::ProviderStatus,
    transcript_store: &TranscriptStore,
    tag_store: &TagStore,
) -> Item {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let mut item = Item {
        name,
        ..Item::default()
    };
    let probed = editroom_media::probe(path);
    match &probed {
        Ok(info) => {
            item.duration_s = info.duration.as_secs_f64();
            item.duration_known = item.duration_s > 0.0;
            if let Some(video) = &info.video {
                item.metadata_keywords.push(video.codec.clone());
            }
            if let Some(audio) = &info.audio {
                item.metadata_keywords.push(audio.codec.clone());
            }
            item.metadata_keywords
                .extend(info.format.split(',').map(str::to_owned));
        }
        Err(error) => eprintln!("real_models: probe failed for {}: {error}", path.display()),
    }

    // --- transcript: cold (cache entry removed first), then warm --------
    let mut request = TranscriptRequest::new(path);
    if let Some(language) = &options.language {
        request = request.language(language.clone());
    }
    let transcript_cold = if whisper_status.available {
        invalidate(
            transcript_store.cache(),
            "transcripts",
            transcript_store.key(whisper, &request),
        );
        let started = Instant::now();
        let outcome = transcript_store.transcribe(whisper, &request);
        Some((started.elapsed(), outcome))
    } else {
        None
    };
    let transcript_warm = if whisper_status.available {
        let started = Instant::now();
        let outcome = transcript_store.transcribe(whisper, &request);
        Some((started.elapsed(), outcome))
    } else {
        None
    };
    let reference = reference_text(path);
    let transcript_json = match &transcript_cold {
        Some((cold, outcome)) => {
            let mut value = json!({
                "cold_ms": cold.as_secs_f64() * 1000.0,
                "outcome": outcome_name(outcome),
                "reason": outcome.reason(),
            });
            match outcome {
                Outcome::Ready(transcript) => {
                    item.transcript_value = Some(transcript.clone());
                    let rtf = item
                        .duration_known
                        .then(|| cold.as_secs_f64() / item.duration_s);
                    let accuracy = reference
                        .as_deref()
                        .map(|text| accuracy(text, &transcript.text()));
                    let probe = probe_words(&options.probe_words, transcript);
                    value["language"] = json!(transcript.language);
                    value["segments"] = json!(transcript.segments.len());
                    value["words"] = json!(transcript.words.len());
                    value["text"] = json!(transcript.text());
                    value["rtf"] = json!(rtf);
                    value["accuracy"] = json!(accuracy);
                    value["sample_words"] = json!(transcript
                        .words
                        .iter()
                        .take(3)
                        .map(|w| json!({"text": w.text, "start": w.start, "end": w.end, "confidence": w.confidence}))
                        .collect::<Vec<_>>());
                    value["probe_words"] = json!(probe);
                    println!(
                        "REAL_ANALYSIS transcript file={} dur={:.3}s cold_ms={:.1} lang={} segments={} words={} rtf={} text={:?}",
                        item.name,
                        item.duration_s,
                        cold.as_secs_f64() * 1000.0,
                        transcript.language,
                        transcript.segments.len(),
                        transcript.words.len(),
                        rtf.map(|v| format!("{v:.4}"))
                            .unwrap_or_else(|| "n/a".to_owned()),
                        transcript.text()
                    );
                    for word in transcript.words.iter().take(3) {
                        println!(
                            "REAL_ANALYSIS words file={} {:?} start={:.3}s end={:.3}s",
                            item.name, word.text, word.start, word.end
                        );
                    }
                    for (word, start, end) in &probe {
                        println!(
                            "REAL_ANALYSIS probe-word file={} {:?} start={:.3}s end={:.3}s",
                            item.name, word, start, end
                        );
                    }
                    if let Some(accuracy) = &accuracy {
                        println!(
                            "REAL_ANALYSIS accuracy file={} metric={} {:.4} ({} / {})",
                            item.name,
                            accuracy.metric,
                            accuracy.value,
                            accuracy.counts,
                            accuracy.reference_length
                        );
                    }
                }
                _ => eprintln!(
                    "real_models: transcript failed for {}: {:?}",
                    item.name,
                    outcome.reason()
                ),
            }
            if let Some((warm, warm_outcome)) = &transcript_warm {
                value["warm_ms"] = json!(warm.as_secs_f64() * 1000.0);
                value["warm_outcome"] = json!(outcome_name(warm_outcome));
                value["warm_same_text"] = json!(match (outcome, warm_outcome) {
                    (Outcome::Ready(a), Outcome::Ready(b)) => a.text() == b.text(),
                    _ => false,
                });
                if matches!(warm_outcome, Outcome::Ready(_)) {
                    println!(
                        "REAL_ANALYSIS cache-hit file={} transcript warm_ms={:.3}",
                        item.name,
                        warm.as_secs_f64() * 1000.0
                    );
                } else {
                    println!(
                        "REAL_ANALYSIS warm-transcript file={} outcome={} warm_ms={:.3} reason={:?}",
                        item.name,
                        outcome_name(warm_outcome),
                        warm.as_secs_f64() * 1000.0,
                        warm_outcome.reason()
                    );
                }
            }
            value
        }
        None => json!({"outcome": "skipped", "reason": whisper_status.reason}),
    };

    // --- tags: cold, then warm ------------------------------------------
    let mut tag_request = TagRequest::new(path);
    if item.duration_known {
        tag_request = tag_request.duration(item.duration_s);
    }
    tag_request = tag_request.frames(options.frames.max(1));
    let tags_json = if tagger_status.available {
        invalidate(
            tag_store.cache(),
            "tags",
            tag_store.key(tagger, &tag_request),
        );
        let started = Instant::now();
        let cold = tag_store.tag(tagger, &tag_request);
        let cold_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        let warm = tag_store.tag(tagger, &tag_request);
        let warm_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut value = json!({
            "cold_ms": cold_ms,
            "warm_ms": warm_ms,
            "outcome": outcome_name(&cold),
            "warm_outcome": outcome_name(&warm),
            "warm_same_tags": match (&cold, &warm) {
                (Outcome::Ready(a), Outcome::Ready(b)) => a == b,
                _ => false,
            },
            "reason": cold.reason(),
        });
        match &cold {
            Outcome::Ready(tags) => {
                item.tags_value = Some(tags.clone());
                let mut sorted: Vec<&editroom_analysis::Tag> = tags.tags.iter().collect();
                sorted.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
                value["count"] = json!(tags.tags.len());
                value["top"] = json!(
                    sorted
                        .iter()
                        .take(12)
                        .map(|tag| json!({
                            "name": tag.name,
                            "confidence": tag.confidence,
                            "times": tag.times,
                            "kind": tag.kind,
                            "source": tag.source,
                        }))
                        .collect::<Vec<_>>()
                );
                println!(
                    "REAL_ANALYSIS tags file={} cold_ms={:.1} warm_ms={:.3} count={} top=[{}]",
                    item.name,
                    cold_ms,
                    warm_ms,
                    tags.tags.len(),
                    sorted
                        .iter()
                        .take(8)
                        .map(|tag| format!(
                            "{} {:.2}@{}",
                            tag.name,
                            tag.confidence,
                            tag.times
                                .iter()
                                .map(|t| format!("{t:.2}"))
                                .collect::<Vec<_>>()
                                .join("/")
                        ))
                        .collect::<Vec<_>>()
                        .join("; ")
                );
            }
            _ => eprintln!(
                "real_models: tagging failed for {}: {:?}",
                item.name,
                cold.reason()
            ),
        }
        value
    } else {
        json!({"outcome": "skipped", "reason": tagger_status.reason})
    };

    item.json = item.to_json(path, transcript_json, tags_json);
    item
}

fn invalidate(cache: &editroom_analysis::JsonCache, namespace: &str, key: Option<String>) {
    if let Some(key) = key
        && let Err(error) = cache.invalidate(namespace, &key)
    {
        eprintln!("real_models: could not remove the cached {namespace} entry {key}: {error}");
    }
}

fn source_name(source: &MatchSource) -> &'static str {
    match source {
        MatchSource::Tags => "tags",
        MatchSource::Transcript => "transcript",
        MatchSource::Filename => "filename",
        MatchSource::Metadata => "metadata",
    }
}

fn outcome_name<T>(outcome: &Outcome<T>) -> &'static str {
    match outcome {
        Outcome::Ready(_) => "ready",
        Outcome::Unavailable { .. } => "unavailable",
        Outcome::Failed { .. } => "failed",
    }
}

fn host_line(host: &Value) -> String {
    format!(
        "{} · {} · {} cpus",
        host["uname"].as_str().unwrap_or("unknown"),
        host["cpu"].as_str().unwrap_or("unknown"),
        host["ncpu"]
    )
}

fn host_facts() -> Value {
    let mut uname = String::new();
    if let Ok(output) = std::process::Command::new("uname").arg("-srm").output() {
        uname = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    }
    let cpu = std::process::Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    json!({
        "uname": uname,
        "cpu": cpu,
        "ncpu": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
    })
}

fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil-from-days (Howard Hinnant's algorithm), no dependency needed.
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// The reference text beside a media file (`<stem>.ref.txt`).
fn reference_text(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let sidecar = path.with_file_name(format!("{stem}.ref.txt"));
    std::fs::read_to_string(sidecar)
        .ok()
        .map(|text| {
            text.lines()
                .filter(|line| !line.starts_with('#'))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|text| !text.trim().is_empty())
}

#[derive(Clone, Debug, serde::Serialize)]
struct Accuracy {
    metric: &'static str,
    value: f64,
    counts: String,
    reference_length: usize,
    reference: String,
    hypothesis: String,
}

fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric() && ch != '\'')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn chars_of(text: &str) -> Vec<char> {
    text.to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn is_cjk(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(ch as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x3040..=0x30FF))
}

/// Levenshtein distance with substitution / deletion / insertion counts.
fn edit_counts(reference: &[String], hypothesis: &[String]) -> (usize, usize, usize, usize) {
    let n = reference.len();
    let m = hypothesis.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = match (i, j) {
                (0, _) => j,
                (_, 0) => i,
                _ => 0,
            };
        }
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(reference[i - 1] != hypothesis[j - 1]);
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    let (mut i, mut j) = (n, m);
    let (mut subs, mut dels, mut ins) = (0, 0, 0);
    while i > 0 || j > 0 {
        if i > 0
            && j > 0
            && dp[i][j] == dp[i - 1][j - 1] + usize::from(reference[i - 1] != hypothesis[j - 1])
        {
            if reference[i - 1] != hypothesis[j - 1] {
                subs += 1;
            }
            i -= 1;
            j -= 1;
        } else if i > 0 && dp[i][j] == dp[i - 1][j] + 1 {
            dels += 1;
            i -= 1;
        } else {
            ins += 1;
            j -= 1;
        }
    }
    (subs, dels, ins, dp[n][m])
}

fn accuracy(reference: &str, hypothesis: &str) -> Accuracy {
    let cjk = is_cjk(reference);
    let (metric, ref_len, subs, dels, ins) = if cjk {
        let r: Vec<String> = chars_of(reference).iter().map(|c| c.to_string()).collect();
        let h: Vec<String> = chars_of(hypothesis).iter().map(|c| c.to_string()).collect();
        let (s, d, i, _) = edit_counts(&r, &h);
        ("cer", r.len(), s, d, i)
    } else {
        let r = words_of(reference);
        let h = words_of(hypothesis);
        let (s, d, i, _) = edit_counts(&r, &h);
        ("wer", r.len(), s, d, i)
    };
    let value = if ref_len == 0 {
        0.0
    } else {
        (subs + dels + ins) as f64 / ref_len as f64
    };
    Accuracy {
        metric,
        value,
        counts: format!("S={subs} D={dels} I={ins}"),
        reference_length: ref_len,
        reference: reference.to_owned(),
        hypothesis: hypothesis.to_owned(),
    }
}

fn probe_words(probes: &[String], transcript: &Transcript) -> Vec<(String, f64, f64)> {
    probes
        .iter()
        .map(|probe| {
            let lowered = probe.to_lowercase();
            transcript
                .words
                .iter()
                .find(|word| {
                    word.text
                        .to_lowercase()
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        == lowered
                })
                .map(|word| (word.text.clone(), word.start, word.end))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .flatten()
        .collect()
}
