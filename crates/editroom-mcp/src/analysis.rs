//! The media-analysis tools' bodies: `analyze_media` (beats, loudness, scene
//! changes), `get_transcript` (whisper-compatible CLI through the analysis
//! crate), `search_media`'s content search (tags + cached transcripts),
//! `note_media` (notes kept on this machine beside the analysis cache) and
//! the pictures `look_at_media` / `get_frame` return (contact sheets, PNG
//! frames).
//!
//! Everything here degrades instead of failing: a missing whisper CLI, tag
//! model or font comes back as `status: "unavailable"` with the reason, like
//! the original's "Hearing speech needs macOS 26 on this Mac."

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use base64::Engine;
use editroom_analysis::{
    ContactSheetOptions, ExternalCmdTagger, JsonCache, Provider, ProviderStatus, SearchEntry,
    SearchIndex, SearchOptions, TagRequest, TagStore, TranscriptRequest, TranscriptStore,
    WhisperCli, contact_sheet, default_cache_dir,
};
use editroom_project::{MediaAsset, MediaKind, Project};
use serde_json::{Value, json};

use crate::protocol::ToolError;
use crate::util::{round3, uuid_string};

/// How much of a sound file `analyze_media` decodes (beats and loudness are
/// settled well within it; a whole-song decode would hold hundreds of MB).
pub(crate) const ANALYZE_MAX_SECS: f64 = 300.0;
/// The rate the beat detector is written for (the original's 22 050 Hz).
const BEAT_RATE: f64 = 22_050.0;
/// Scene sampling: two frames a second, at most this many per video.
const SCENE_SAMPLES_PER_SEC: f64 = 2.0;
const SCENE_MAX_SAMPLES: usize = 600;
/// Mean-luma / histogram distance above which a sampled step is a cut.
const SCENE_CUT_DISTANCE: f32 = 0.22;
/// The long side of a `get_frame` picture (the original's 640 pixels).
pub(crate) const FRAME_MAX_SIDE: u32 = 640;

/// `analyze_media` for a sound file: tempo, beats, bar starts and loudness
/// over the first [`ANALYZE_MAX_SECS`].
pub(crate) fn analyze_audio(path: &Path, duration: f64) -> Result<Value, ToolError> {
    let window = duration.clamp(0.0, ANALYZE_MAX_SECS);
    if window < 6.0 {
        return Ok(json!({
            "duration": round3(duration),
            "bpm": Value::Null,
            "note": "the sound is shorter than the six seconds beat tracking needs.",
        }));
    }
    let pcm = editroom_media::decode_audio_stereo(
        path,
        Duration::ZERO,
        Duration::from_secs_f64(window),
        48_000,
    )
    .map_err(|error| ToolError::new(format!("Couldn't read the sound: {error}")))?;
    let mut out = json!({
        "duration": round3(duration),
        "bpm": Value::Null,
    });
    let mono = resample_mono(&pcm.samples, 2, 48_000.0, BEAT_RATE);
    match editroom_audio::detect_beats(&mono, BEAT_RATE) {
        Some(music) => {
            let bars: Vec<Value> = music
                .beats
                .iter()
                .enumerate()
                .filter(|(index, _)| music.is_bar_start(*index))
                .map(|(_, beat)| json!(round3(*beat)))
                .take(80)
                .collect();
            out["bpm"] = json!(round3(music.bpm));
            out["beat_length"] = json!(round3(music.period()));
            out["beat_count"] = json!(music.beats.len());
            out["first_beat"] = json!(music.beats.first().map(|b| round3(*b)));
            out["bar_starts"] = Value::Array(bars);
        }
        None => {
            out["bpm"] = Value::Null;
            out["note"] = json!(format!(
                "no steady beat found in the first {}s.",
                round3(window)
            ));
        }
    }
    out["duration"] = json!(round3(duration));
    match editroom_audio::measure(&pcm.samples, 2, 48_000) {
        Some(loudness) => {
            out["loudness_lufs"] = json!(round3(loudness.lufs));
            out["true_peak_dbtp"] = json!(round3(loudness.true_peak_db));
        }
        None => {
            out["loudness_lufs"] = Value::Null;
        }
    }
    if window < duration - 1e-6 {
        out["analysed_seconds"] = json!(round3(window));
    }
    Ok(out)
}

/// `analyze_media` for a video: scene changes and brightness from evenly
/// sampled frames; the model-based answers are listed as unavailable.
pub(crate) fn analyze_video(path: &Path, asset: &MediaAsset) -> Value {
    let duration = asset.duration.max(0.0);
    let mut out = json!({
        "duration": round3(duration),
        "width": asset.width,
        "height": asset.height,
        "fps": round3(asset.fps),
        "has_audio": asset.has_audio,
    });
    let samples = ((duration * SCENE_SAMPLES_PER_SEC).round() as usize).clamp(2, SCENE_MAX_SAMPLES);
    match editroom_media::filmstrip(
        path,
        Duration::ZERO,
        Duration::from_secs_f64(duration.max(0.001)),
        samples,
        32,
    ) {
        Ok(frames) if !frames.is_empty() => {
            let stats: Vec<FrameStat> = frames.iter().map(frame_stat).collect();
            let cuts: Vec<Value> = stats
                .windows(2)
                .filter_map(|pair| {
                    let distance = pair[0].distance_to(&pair[1]);
                    (distance > SCENE_CUT_DISTANCE).then(|| json!(round3(pair[1].time)))
                })
                .collect();
            let brightness = stats.iter().map(|s| s.mean_luma).sum::<f32>() / stats.len() as f32;
            out["average_brightness"] = json!(round3(brightness as f64));
            out["scene_changes"] = Value::Array(cuts.clone());
            out["shot_count"] = json!(cuts.len() + 1);
            out["scene_sample_interval"] = json!(round3(duration / samples.max(1) as f64));
        }
        Ok(_) => {}
        Err(error) => {
            out["note"] = json!(format!("couldn't sample frames for scene changes: {error}"));
        }
    }
    out["unavailable"] = json!([
        "best_moments",
        "has_faces",
        "filmed",
        "looks_like_a_screenshot_or_document"
    ]);
    out["unavailable_reason"] = json!(
        "those need the on-device scene/face/aesthetics model (Vision on macOS); this build has no bundled model, so it analyses frames statistically only"
    );
    out
}

struct FrameStat {
    time: f64,
    mean_luma: f32,
    histogram: [f32; 16],
}

fn frame_stat(frame: &editroom_media::BgraFrame) -> FrameStat {
    let mut histogram = [0_f32; 16];
    let mut sum = 0_f64;
    let mut count = 0_u64;
    for pixel in frame.data.as_chunks::<4>().0 {
        let luma =
            0.114 * f64::from(pixel[0]) + 0.587 * f64::from(pixel[1]) + 0.299 * f64::from(pixel[2]);
        sum += luma;
        count += 1;
        let bin = ((luma / 16.0) as usize).min(15);
        histogram[bin] += 1.0;
    }
    let total = histogram.iter().sum::<f32>().max(1.0);
    for value in &mut histogram {
        *value /= total;
    }
    FrameStat {
        time: frame.pts.as_secs_f64(),
        mean_luma: (sum / count.max(1) as f64 / 255.0) as f32,
        histogram,
    }
}

impl FrameStat {
    /// Half the mean-luma change plus half the histogram distance (0…1).
    fn distance_to(&self, next: &FrameStat) -> f32 {
        let luma = (self.mean_luma - next.mean_luma).abs();
        let intersection: f32 = self
            .histogram
            .iter()
            .zip(next.histogram.iter())
            .map(|(a, b)| a.min(*b))
            .sum();
        0.5 * luma + 0.5 * (1.0 - intersection)
    }
}

/// Linear-interpolation resample of interleaved PCM to `channels_out` (1 or
/// 2) at `rate_out`; for the beat detector's 22 050 Hz mono input.
fn resample_mono(samples: &[f32], channels: usize, rate_in: f64, rate_out: f64) -> Vec<f32> {
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    let out_frames = (frames as f64 * rate_out / rate_in) as usize;
    let mut out = Vec::with_capacity(out_frames);
    for index in 0..out_frames {
        let position = index as f64 * rate_in / rate_out;
        let base = position.floor() as usize;
        let frac = (position - base as f64) as f32;
        let mut value = 0.0_f32;
        for channel in 0..channels {
            let a = f64::from(
                samples
                    .get(base * channels + channel)
                    .copied()
                    .unwrap_or(0.0),
            );
            let b = f64::from(
                samples
                    .get((base + 1) * channels + channel)
                    .copied()
                    .unwrap_or(0.0),
            );
            value += (a + (b - a) * f64::from(frac)) as f32;
        }
        out.push(value / channels as f32);
    }
    out
}

// ---- Transcripts ----------------------------------------------------------

/// The whisper-compatible CLI the tools use, discovered from the environment
/// the analysis crate documents (`EDITROOM_WHISPER_*`).
pub(crate) fn transcript_provider() -> WhisperCli {
    WhisperCli::discover()
}

/// `get_transcript`: runs (or reuses) the whisper CLI through the analysis
/// crate's cache and shapes the answer like the original `transcriptJSON`.
pub(crate) fn transcript(provider: &WhisperCli, asset: &MediaAsset, words: bool) -> Value {
    let path = Path::new(asset.url());
    let mut out = json!({
        "asset_id": uuid_string(asset.id),
        "name": asset.name,
        "duration": round3(asset.duration),
    });
    if asset.kind == MediaKind::Image || (asset.kind == MediaKind::Video && !asset.has_audio) {
        out["status"] = json!("no_sound");
        out["note"] = json!(format!("{} has no sound.", asset.name));
        return out;
    }
    let store = TranscriptStore::with_default_dir();
    let request = TranscriptRequest::new(path).word_timestamps(words);
    let outcome = store.transcribe(provider, &request);
    match outcome {
        editroom_analysis::Outcome::Ready(transcript) => {
            if transcript.words.is_empty() && transcript.segments.is_empty() {
                out["status"] = json!("no_speech");
                out["note"] = json!("Nobody talks in it (or only music or noise).");
                return out;
            }
            out["status"] = json!("ready");
            out["language"] = json!(transcript.language);
            out["provider"] = json!(transcript.provider);
            out["times"] =
                json!("Seconds in the file. A clip plays the file from its source_start.");
            let sentences: Vec<Value> = transcript
                .sentences(0.5)
                .iter()
                .map(|segment| {
                    json!({"start": round3(segment.start), "end": round3(segment.end), "text": segment.text})
                })
                .collect();
            out["sentences"] = Value::Array(sentences);
            // Silences of half a second or more, where cuts can go.
            let talk = transcript.speech(0.5);
            let mut pauses: Vec<Value> = Vec::new();
            let mut at = 0.0;
            for span in &talk {
                if span.start - at >= 0.5 {
                    pauses.push(json!({"start": round3(at), "end": round3(span.start)}));
                }
                at = span.end;
            }
            if asset.duration - at >= 0.5 {
                pauses.push(json!({"start": round3(at), "end": round3(asset.duration)}));
            }
            out["pauses"] = Value::Array(pauses);
            if words {
                let list: Vec<Value> = transcript
                    .words
                    .iter()
                    .map(|word| json!([round3(word.start), round3(word.end), word.text]))
                    .collect();
                out["words"] = Value::Array(list);
            }
        }
        editroom_analysis::Outcome::Unavailable { reason, .. } => {
            out["status"] = json!("unavailable");
            out["note"] = json!(reason);
        }
        editroom_analysis::Outcome::Failed { error, .. } => {
            out["status"] = json!("failed");
            out["note"] = json!(format!(
                "Couldn't hear what's said in {}: {error}",
                asset.name
            ));
        }
    }
    out
}

// ---- Content search -------------------------------------------------------

/// What `search_media` found, shaped like the original (`shows` with tag
/// times, `said` with where it is said, and notes on what was not searched).
pub(crate) fn search(project: &Project, shows: &str, said: &str) -> Value {
    let provider = transcript_provider();
    let tagger = ExternalCmdTagger::discover();
    let tagger_status: ProviderStatus = editroom_analysis::Tagger::status(&tagger);
    let transcripts = TranscriptStore::with_default_dir();
    let tags = TagStore::with_default_dir();
    let mut entries: Vec<SearchEntry> = Vec::with_capacity(project.assets.len());
    let mut cached_transcripts: Vec<Option<editroom_analysis::Transcript>> =
        Vec::with_capacity(project.assets.len());
    for asset in &project.assets {
        let path = PathBuf::from(asset.url());
        let request = TranscriptRequest::new(&path);
        let transcript = transcripts.cached(&provider, &request);
        let asset_tags = tags.cached(&tagger, &TagRequest::new(&path).duration(asset.duration));
        cached_transcripts.push(transcript.clone());
        entries.push(SearchEntry {
            asset_id: uuid_string(asset.id),
            path,
            name: asset.name.clone(),
            duration: asset.duration,
            tags: asset_tags,
            transcript,
            metadata_keywords: vec![format!("{:?}", asset.kind).to_lowercase()],
        });
    }
    let index = SearchIndex::new(entries, tagger_status.clone());
    let mut notes: Vec<String> = Vec::new();
    let shows = shows.trim();
    let said = said.trim();
    let mut order: Vec<(String, Value)> = Vec::new();
    let shows_lower = shows.to_lowercase();
    let show_words: Vec<&str> = shows_lower
        .split_whitespace()
        .filter(|word| !["a", "an", "the", "of", "in", "on", "at", "with"].contains(word))
        .collect();
    if !show_words.is_empty() {
        let response = index.query(shows, &SearchOptions::default());
        if response.degraded
            && let Some(reason) = &response.reason
        {
            notes.push(format!(
                "semantic scene tags unavailable ({reason}); shows matched names, paths and cached transcripts only"
            ));
        }
        let mut unseen = 0usize;
        for (position, asset) in project.assets.iter().enumerate() {
            let entry = &index.entries()[position];
            if entry.tags.is_none() && asset.kind != MediaKind::Audio {
                unseen += 1;
            }
            let name_lower = asset.name.to_lowercase();
            let name_hit = show_words.iter().all(|word| name_lower.contains(word));
            let path_lower = asset.path.to_lowercase();
            let url_lower = asset.url().to_lowercase();
            let path_hit = show_words
                .iter()
                .all(|word| path_lower.contains(word) || url_lower.contains(word));
            let transcript_hit = cached_transcripts[position]
                .as_ref()
                .is_some_and(|transcript| transcript_mentions_all(transcript, &show_words));
            let tag_hits = entry
                .tags
                .as_ref()
                .map(|tags| tags.matching_with(&shows_lower, true))
                .unwrap_or_default();
            if !name_hit && !path_hit && !transcript_hit && tag_hits.is_empty() {
                continue;
            }
            let mut hit = json!({"asset_id": uuid_string(asset.id), "name": asset.name});
            let matched: Vec<Value> = tag_hits
                .iter()
                .map(|tag| {
                    json!({
                        "tag": tag.name,
                        "times": tag.times.iter().take(8).map(|t| round3(*t)).collect::<Vec<_>>(),
                    })
                })
                .collect();
            if !matched.is_empty() {
                hit["shows"] = Value::Array(matched);
                hit["matched_in"] = json!("scene tags");
            } else if name_hit {
                hit["matched_in"] = json!("name");
            } else if path_hit {
                hit["matched_in"] = json!("path");
            } else {
                hit["matched_in"] = json!("transcript");
            }
            order.push((uuid_string(asset.id), hit));
        }
        if unseen > 0 {
            notes.push(format!(
                "{unseen} item{} {} been looked through yet",
                if unseen == 1 { "" } else { "s" },
                if unseen == 1 { "hasn't" } else { "haven't" }
            ));
        }
    }
    if !said.is_empty() {
        let mut unheard = 0usize;
        for (position, asset) in project.assets.iter().enumerate() {
            if asset.kind == MediaKind::Image {
                continue;
            }
            let Some(transcript) = &cached_transcripts[position] else {
                unheard += 1;
                continue;
            };
            let places: Vec<Value> = transcript
                .occurrences(said)
                .iter()
                .take(10)
                .map(|occurrence| {
                    json!({"start": round3(occurrence.start), "end": round3(occurrence.end), "words": occurrence.context})
                })
                .collect();
            if places.is_empty() {
                continue;
            }
            let hit =
                json!({"asset_id": uuid_string(asset.id), "name": asset.name, "said": places});
            order.push((uuid_string(asset.id), hit));
        }
        if unheard > 0 {
            notes.push(format!(
                "{unheard} haven't been heard yet (get_transcript hears one now)"
            ));
        }
        if !provider.available()
            && let Some(reason) = Provider::status(&provider).reason
        {
            notes.push(format!("transcripts unavailable ({reason})"));
        }
    }
    // Merge the `shows` and `said` hits of one asset.
    let mut merged: Vec<Value> = Vec::new();
    for (id, hit) in order {
        if let Some(existing) = merged
            .iter_mut()
            .find(|value| value.get("asset_id").and_then(Value::as_str) == Some(id.as_str()))
        {
            if let (Some(existing), Some(new)) = (existing.as_object_mut(), hit.as_object()) {
                for (key, value) in new {
                    existing.insert(key.clone(), value.clone());
                }
            }
        } else {
            merged.push(hit);
        }
    }
    let found = merged;
    let mut out = json!({
        "found": found,
        "count": found.len(),
        "times": "Seconds in each file, like source_start.",
        "degraded": index.degraded(),
    });
    if !notes.is_empty() {
        out["note"] = json!(notes.join("; ") + ".");
    }
    out
}

/// Whether a cached transcript contains every query word (as a prefix-aware
/// token, the same "typing" rule the rest of search uses).
fn transcript_mentions_all(transcript: &editroom_analysis::Transcript, words: &[&str]) -> bool {
    !words.is_empty() && words.iter().all(|word| transcript.says(word, true))
}

// ---- Notes ----------------------------------------------------------------

/// The on-machine store for media notes (never in the project, like the
/// original's `MediaNotes`), beside the analysis cache.
fn notes_cache() -> JsonCache {
    JsonCache::new(default_cache_dir())
}

/// A stable key for an asset's path (the same FNV-1a the analysis cache
/// uses for its fingerprints, over the absolute path alone so a note
/// survives the file being replaced or moved next to the project).
fn note_key(path: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The note saved for the asset at `path`, if any.
pub(crate) fn load_note(path: &Path) -> Option<String> {
    let value: Value = notes_cache().read("notes", &note_key(path))?;
    value.get("text").and_then(Value::as_str).map(str::to_owned)
}

/// Saves (replacing) the note for the asset at `path`.
pub(crate) fn save_note(path: &Path, text: &str) -> Result<(), ToolError> {
    let saved = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    notes_cache()
        .write(
            "notes",
            &note_key(path),
            &json!({"text": text, "saved": saved}),
        )
        .map_err(|error| ToolError::new(format!("cannot save the note: {error}")))
}

// ---- Pictures -------------------------------------------------------------

/// `look_at_media`'s contact sheet as base64 JPEG plus the frame times.
pub(crate) fn contact_sheet_jpeg(
    path: &Path,
    frames: usize,
    times: Option<Vec<f64>>,
) -> Result<(String, Vec<f64>, u32, u32), ToolError> {
    let options = ContactSheetOptions {
        frames: frames.clamp(1, 12),
        times: times.map(|list| list.into_iter().take(12).collect()),
        ..ContactSheetOptions::default()
    };
    let sheet = contact_sheet(path, &options)
        .map_err(|error| ToolError::new(format!("Couldn't look at the media: {error}")))?;
    let data = base64::engine::general_purpose::STANDARD.encode(&sheet.jpeg);
    Ok((data, sheet.times, sheet.width, sheet.height))
}

/// `get_frame`'s picture: the composed frame scaled so its long side is
/// `max_side`, as base64 PNG.
pub(crate) fn frame_png(
    frame: &editroom_editor::PreviewFrame,
    max_side: u32,
) -> Result<(String, u32, u32), ToolError> {
    let (width, height) = (frame.width, frame.height);
    let mut rgba = Vec::with_capacity(frame.data.len());
    for pixel in frame.data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
    }
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| ToolError::new("frame has no pixels"))?;
    let scale = f64::from(max_side) / f64::from(width.max(height).max(1));
    let (out_width, out_height) = if scale < 1.0 {
        let w = ((f64::from(width) * scale).round() as u32).max(1);
        let h = ((f64::from(height) * scale).round() as u32).max(1);
        (w, h)
    } else {
        (width, height)
    };
    let resized = image::imageops::resize(
        &image,
        out_width,
        out_height,
        image::imageops::FilterType::Triangle,
    );
    let mut bytes = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    image::ImageEncoder::write_image(
        encoder,
        resized.as_raw(),
        out_width,
        out_height,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|error| ToolError::new(format!("cannot encode the frame: {error}")))?;
    Ok((
        base64::engine::general_purpose::STANDARD.encode(&bytes),
        out_width,
        out_height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_resample_averages_channels_and_keeps_the_span() {
        let stereo = vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
        let mono = resample_mono(&stereo, 2, 48_000.0, 24_000.0);
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 0.0).abs() < 1e-6, "{mono:?}");
        assert!((mono[1] - 2.0).abs() < 1e-6, "{mono:?}");
        // An asymmetric pair is averaged to mono.
        let two_frames = vec![0.0, 1.0, 0.0, 1.0];
        let mono = resample_mono(&two_frames, 2, 48_000.0, 24_000.0);
        assert_eq!(mono.len(), 1);
        assert!((mono[0] - 0.5).abs() < 1e-6, "{mono:?}");
    }

    #[test]
    fn cached_transcript_show_words_match_every_word() {
        let word = |start: f64, text: &str| editroom_analysis::transcript::Word {
            start,
            end: start + 0.4,
            text: text.to_owned(),
            confidence: None,
        };
        let transcript = editroom_analysis::Transcript {
            language: "en".to_owned(),
            provider: "test".to_owned(),
            provider_version: "1".to_owned(),
            words: vec![
                word(0.0, "a"),
                word(0.5, "dog"),
                word(1.0, "on"),
                word(1.5, "the"),
                word(2.0, "beach"),
            ],
            segments: Vec::new(),
        };
        assert!(transcript_mentions_all(&transcript, &["dog", "beach"]));
        assert!(transcript_mentions_all(&transcript, &["bea"]));
        assert!(!transcript_mentions_all(&transcript, &["cat"]));
        assert!(!transcript_mentions_all(&transcript, &["dog", "cat"]));
        assert!(!transcript_mentions_all(&transcript, &[]));
    }

    #[test]
    fn notes_round_trip_by_path() {
        let dir = std::env::temp_dir().join(format!("editroom-mcp-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("clip.mp4");
        assert_eq!(load_note(&path), None);
        save_note(&path, "0-3s a test").expect("save");
        assert_eq!(load_note(&path).as_deref(), Some("0-3s a test"));
        save_note(&path, "replaced").expect("save");
        assert_eq!(load_note(&path).as_deref(), Some("replaced"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
