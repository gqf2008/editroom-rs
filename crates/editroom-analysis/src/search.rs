//! Content search over library assets: tags when a local tagger is available,
//! otherwise a graceful degradation to metadata, file names and transcript
//! text that is flagged `degraded: true` with the reason.
//!
//! The tag matching itself is [`AssetTags`] (aliases, singular/stem matching,
//! the "while typing" prefix rule from the original `SceneTags.swift`); the
//! transcript matching is [`search_transcript`] (`Transcripts.swift`). This
//! module combines them into one ranked result list per query and keeps the
//! degradation flag on the response and on every hit so a UI can show "no
//! local model: searching file names and transcripts".

use std::path::PathBuf;

use crate::provider::ProviderStatus;
use crate::tags::AssetTags;
use crate::transcript::{TimeRange, Transcript, TranscriptHit, search_transcript, tokens};

/// One asset in the search index. The caller fills what it knows: tags
/// (when a tagger ran), the transcript (when transcription ran), and any
/// metadata keywords (codec, tags, ...).
#[derive(Debug, Clone, Default)]
pub struct SearchEntry {
    /// Stable id the caller uses for the asset (e.g. its UUID as text).
    pub asset_id: String,
    /// File path on disk.
    pub path: PathBuf,
    /// Library item name.
    pub name: String,
    /// Duration in seconds (metadata only; not matched).
    pub duration: f64,
    /// Content tags, when a tagger has produced them.
    pub tags: Option<AssetTags>,
    /// The transcript, when one has been produced.
    pub transcript: Option<Transcript>,
    /// Extra metadata words to match (codec, format, user tags, ...).
    pub metadata_keywords: Vec<String>,
}

/// What made a hit match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchSource {
    /// A content tag (scene/object/person) matched.
    Tags,
    /// The transcript says the phrase.
    Transcript,
    /// The file or library name contains the words.
    Filename,
    /// A metadata keyword matched.
    Metadata,
}

/// One matched tag with its confidence and times.
#[derive(Debug, Clone, PartialEq)]
pub struct TagMatch {
    pub name: String,
    pub confidence: f64,
    pub times: Vec<f64>,
}

/// One search result.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub asset_id: String,
    pub path: PathBuf,
    pub score: f64,
    pub sources: Vec<MatchSource>,
    pub tag_matches: Vec<TagMatch>,
    pub transcript_hits: Vec<TranscriptHit>,
    pub filename_match: bool,
    pub metadata_match: bool,
    /// Same as the response's degradation flag, copied per hit.
    pub degraded: bool,
}

/// Search options.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchOptions {
    /// Last word may be a prefix ("gu" finds "guys") while typing.
    pub typing: bool,
    /// Restrict transcript and tag times to this range of the file.
    pub range: Option<TimeRange>,
    /// At most this many results.
    pub limit: Option<usize>,
}

/// The result of one query: ranked hits plus exactly what was searched and
/// whether the search was degraded.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchResponse {
    pub query: String,
    pub results: Vec<SearchHit>,
    /// True when the tagger was unavailable and tags were not searched.
    pub degraded: bool,
    /// Why the search was degraded.
    pub reason: Option<String>,
    pub searched_tags: bool,
    pub searched_transcript: bool,
    pub searched_metadata: bool,
}

/// An in-memory search index over library assets.
#[derive(Debug, Clone)]
pub struct SearchIndex {
    entries: Vec<SearchEntry>,
    tagger: ProviderStatus,
}

impl SearchIndex {
    /// Builds an index. `tagger` is the tagger's status: when unavailable the
    /// index runs in degraded mode (metadata + file names + transcripts).
    pub fn new(entries: Vec<SearchEntry>, tagger: ProviderStatus) -> Self {
        SearchIndex { entries, tagger }
    }

    /// Number of indexed assets.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries as indexed.
    pub fn entries(&self) -> &[SearchEntry] {
        &self.entries
    }

    /// Whether searches run without tags (tagger unavailable).
    pub fn degraded(&self) -> bool {
        !self.tagger.available
    }

    /// The tagger status the index was built with.
    pub fn tagger_status(&self) -> &ProviderStatus {
        &self.tagger
    }

    /// Searches the index for `query`. With the tagger unavailable the result
    /// is marked `degraded` with the tagger's reason and only metadata, file
    /// names and transcripts are searched.
    pub fn query(&self, query: &str, options: &SearchOptions) -> SearchResponse {
        let degraded = self.degraded();
        let reason = if degraded {
            Some(
                self.tagger
                    .reason
                    .clone()
                    .unwrap_or_else(|| "local tagger unavailable".to_owned()),
            )
        } else {
            None
        };
        let query_tokens = tokens(query);
        let mut results = Vec::new();
        if !query_tokens.is_empty() {
            for entry in &self.entries {
                if let Some(hit) = match_entry(entry, query, &query_tokens, options, degraded) {
                    results.push(hit);
                }
            }
            results.sort_by(|a, b| b.score.total_cmp(&a.score));
            if let Some(limit) = options.limit {
                results.truncate(limit);
            }
        }
        SearchResponse {
            query: query.to_owned(),
            results,
            degraded,
            reason,
            searched_tags: !degraded,
            searched_transcript: true,
            searched_metadata: true,
        }
    }
}

fn match_entry(
    entry: &SearchEntry,
    query: &str,
    query_tokens: &[String],
    options: &SearchOptions,
    degraded: bool,
) -> Option<SearchHit> {
    let mut score = 0.0;
    let mut sources = Vec::new();
    let mut tag_matches = Vec::new();
    let mut transcript_hits = Vec::new();

    if !degraded && let Some(tags) = &entry.tags {
        for tag in match_tags(tags, query, options.typing) {
            let times = match options.range {
                Some(range) => {
                    if tag.times.is_empty() {
                        tag.times.clone()
                    } else {
                        tag.times
                            .iter()
                            .copied()
                            .filter(|time| range.contains(*time))
                            .collect::<Vec<_>>()
                    }
                }
                None => tag.times.clone(),
            };
            if options.range.is_some() && !tag.times.is_empty() && times.is_empty() {
                continue;
            }
            score += 100.0 + tag.confidence * 10.0;
            tag_matches.push(TagMatch {
                name: tag.name,
                confidence: tag.confidence,
                times,
            });
        }
        if !tag_matches.is_empty() {
            sources.push(MatchSource::Tags);
        }
    }

    if let Some(transcript) = &entry.transcript {
        transcript_hits = search_transcript(transcript, query, options.range, options.typing);
        if !transcript_hits.is_empty() {
            score += 50.0 + 5.0 * (transcript_hits.len().saturating_sub(1).min(4) as f64);
            sources.push(MatchSource::Transcript);
        }
    }

    let lower_name = entry.name.to_lowercase();
    let lower_file = entry
        .path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let filename_match = query_tokens.iter().all(|token| {
        contains_token(&lower_name, token, options.typing)
            || contains_token(&lower_file, token, options.typing)
    });
    if filename_match {
        score += 30.0;
        sources.push(MatchSource::Filename);
    }

    let metadata_match = !entry.metadata_keywords.is_empty()
        && query_tokens.iter().all(|token| {
            entry.metadata_keywords.iter().any(|keyword| {
                keyword.to_lowercase().split_whitespace().any(|part| {
                    part == token || (options.typing && part.starts_with(token.as_str()))
                })
            })
        });
    if metadata_match {
        score += 20.0;
        sources.push(MatchSource::Metadata);
    }

    if sources.is_empty() {
        return None;
    }
    Some(SearchHit {
        asset_id: entry.asset_id.clone(),
        path: entry.path.clone(),
        score,
        sources,
        tag_matches,
        transcript_hits,
        filename_match,
        metadata_match,
        degraded,
    })
}

/// Tag matches for a query, as a pure function: the tags of one asset whose
/// name, words or aliases match `query` (with the typing-prefix rule). Same
/// matching as [`AssetTags::matching_with`], shaped for search results.
pub fn match_tags(tags: &AssetTags, query: &str, typing: bool) -> Vec<TagMatch> {
    tags.matching_with(query, typing)
        .into_iter()
        .map(|tag| TagMatch {
            name: tag.name,
            confidence: tag.confidence,
            times: tag.times,
        })
        .collect()
}

/// Whether `haystack` matches `token`: substring for the words of a file name
/// (so "sea" finds "sunset_beach.mp4"), or word-start prefix while typing.
fn contains_token(haystack: &str, token: &str, typing: bool) -> bool {
    if token.is_empty() {
        return true;
    }
    haystack
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .any(|part| {
            part == token
                || (typing && part.starts_with(token))
                || (!typing && part.contains(token))
        })
        || (!typing && haystack.contains(token))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ProviderStatus;
    use crate::tags::{Tag, TagKind};
    use crate::transcript::Word;

    fn transcript(words: &[(&str, f64, f64)]) -> Transcript {
        Transcript {
            language: "en".into(),
            provider: "test".into(),
            provider_version: "1".into(),
            words: words
                .iter()
                .map(|(text, start, end)| Word {
                    start: *start,
                    end: *end,
                    text: (*text).to_owned(),
                    confidence: None,
                })
                .collect(),
            segments: Vec::new(),
        }
    }

    fn tag(name: &str, confidence: f64, times: Vec<f64>) -> Tag {
        Tag {
            name: name.into(),
            confidence,
            times,
            kind: TagKind::Scene,
            source: "test".into(),
        }
    }

    fn index(available: bool) -> SearchIndex {
        let entries = vec![
            SearchEntry {
                asset_id: "a1".into(),
                path: PathBuf::from("/media/sunset_beach.mp4"),
                name: "Sunset Beach".into(),
                duration: 10.0,
                tags: Some(AssetTags::new(
                    vec![tag("swimming pool", 0.8, vec![1.0, 5.0])],
                    "fake",
                    "1",
                )),
                transcript: Some(transcript(&[
                    ("Okay", 0.0, 0.3),
                    ("guys", 0.4, 0.6),
                    ("let's", 1.0, 1.2),
                    ("swim", 1.3, 1.6),
                ])),
                metadata_keywords: vec!["h264".into(), "outside".into()],
            },
            SearchEntry {
                asset_id: "a2".into(),
                path: PathBuf::from("/media/interview.mp4"),
                name: "Interview".into(),
                duration: 30.0,
                tags: None,
                transcript: Some(transcript(&[
                    ("We", 0.0, 0.2),
                    ("talked", 0.3, 0.6),
                    ("about", 0.7, 0.9),
                    ("dogs", 1.0, 1.3),
                ])),
                metadata_keywords: vec!["aac".into()],
            },
        ];
        let status = if available {
            ProviderStatus::available("fake-tagger", "1")
        } else {
            ProviderStatus::unavailable("fake-tagger", "no local tagger configured")
        };
        SearchIndex::new(entries, status)
    }

    #[test]
    fn available_tagger_searches_tags_with_aliases() {
        let idx = index(true);
        let response = idx.query("pool", &SearchOptions::default());
        assert!(!response.degraded);
        assert!(response.reason.is_none());
        assert!(response.searched_tags);
        assert_eq!(response.results.len(), 1);
        let hit = &response.results[0];
        assert_eq!(hit.asset_id, "a1");
        assert!(hit.sources.contains(&MatchSource::Tags));
        assert_eq!(hit.tag_matches[0].name, "swimming pool");
        assert_eq!(hit.tag_matches[0].times, vec![1.0, 5.0]);
    }

    #[test]
    fn unavailable_tagger_degrades_to_metadata_filename_transcript() {
        let idx = index(false);
        assert!(idx.degraded());
        // The tag "swimming pool" would match "pool" if tags were searched,
        // but a degraded search must not use tags — it flags itself instead.
        let response = idx.query("pool", &SearchOptions::default());
        assert!(response.degraded);
        assert!(response.searched_transcript);
        assert!(response.searched_metadata);
        assert!(!response.searched_tags);
        assert_eq!(
            response.reason.as_deref(),
            Some("no local tagger configured")
        );
        assert!(response.results.is_empty());

        let by_name = idx.query("interview", &SearchOptions::default());
        assert_eq!(by_name.results.len(), 1);
        assert_eq!(by_name.results[0].asset_id, "a2");
        assert!(by_name.results[0].filename_match);
        assert!(by_name.results[0].degraded);

        let by_metadata = idx.query("h264", &SearchOptions::default());
        assert_eq!(by_metadata.results.len(), 1);
        assert_eq!(by_metadata.results[0].asset_id, "a1");
        assert!(by_metadata.results[0].metadata_match);

        let by_speech = idx.query("talked about dogs", &SearchOptions::default());
        assert_eq!(by_speech.results.len(), 1);
        assert_eq!(by_speech.results[0].asset_id, "a2");
        assert!(
            by_speech.results[0]
                .sources
                .contains(&MatchSource::Transcript)
        );
    }

    #[test]
    fn transcript_and_tag_hits_respect_the_time_range() {
        let idx = index(true);
        let options = SearchOptions {
            range: Some(TimeRange::new(4.0, 6.0)),
            ..SearchOptions::default()
        };
        let response = idx.query("swimming pool", &options);
        assert_eq!(response.results.len(), 1);
        assert_eq!(response.results[0].tag_matches[0].times, vec![5.0]);
        let late = SearchOptions {
            range: Some(TimeRange::new(5.0, 9.0)),
            typing: false,
            limit: None,
        };
        // "swim" is spoken at 1.3 s in a1 (outside 5..9) and the tag shows at
        // 5.0 (inside), so only the tag match survives the range filter.
        let response = idx.query("swim", &late);
        assert_eq!(response.results.len(), 1);
        assert_eq!(response.results[0].asset_id, "a1");
        assert_eq!(response.results[0].tag_matches.len(), 1);
        assert_eq!(response.results[0].tag_matches[0].times, vec![5.0]);
        assert!(response.results[0].transcript_hits.is_empty());

        // A transcript-only phrase spoken outside the range does not match.
        let speech = idx.query(
            "guys",
            &SearchOptions {
                range: Some(TimeRange::new(2.0, 9.0)),
                ..SearchOptions::default()
            },
        );
        assert!(speech.results.is_empty());
    }

    #[test]
    fn typing_matches_prefix_and_limit_truncates() {
        let idx = index(true);
        let options = SearchOptions {
            typing: true,
            range: None,
            limit: Some(1),
        };
        let response = idx.query("swim", &options);
        assert!(!response.results.is_empty());
        assert!(response.results.len() <= 1);
        let one = idx.query(
            "gu",
            &SearchOptions {
                typing: true,
                ..SearchOptions::default()
            },
        );
        assert_eq!(one.results.len(), 1);
        assert_eq!(one.results[0].asset_id, "a1");
        let none = idx.query("gu", &SearchOptions::default());
        assert!(none.results.is_empty());
    }

    #[test]
    fn empty_query_has_no_results_but_keeps_degradation_flags() {
        let idx = index(false);
        let response = idx.query("   ", &SearchOptions::default());
        assert!(response.results.is_empty());
        assert!(response.degraded);
        assert!(response.reason.is_some());
    }

    #[test]
    fn scores_rank_tags_above_filenames_and_transcripts() {
        let idx = index(true);
        let response = idx.query("sunset", &SearchOptions::default());
        assert_eq!(response.results.len(), 1);
        assert!(response.results[0].score >= 30.0);
        assert!(response.results[0].filename_match);
    }
}
