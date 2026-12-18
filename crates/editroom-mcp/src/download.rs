//! `download_media`: fetch one audio file over HTTP(S) into the project's
//! "Downloaded Music" folder, the way the original's `MCP/MediaDownload.swift`
//! does — only audio is kept, the file is verified as playable sound before
//! it is accepted, and where it came from and what its licence allows are
//! written down beside it (`Sources.txt`).
//!
//! Guards (original + additions for a headless server):
//! - `https://` only; plain `http://` is accepted for loopback hosts alone
//!   (a local relay, or the test's fake server) so nothing travels in clear.
//! - 2xx only; a web page (`text/*`, `*html*`, `*json*`) is refused.
//! - Non-empty and at most 200 MiB, streamed to a private `.part` file and
//!   counted on the way in (an over-long body is cut off, not buffered).
//! - One overall timeout (120 s like the original's request timeout), at
//!   most five redirects.
//! - Every failure removes the partial file; nothing is kept half-written.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::protocol::ToolError;

/// Audio extensions the original keeps (`MediaDownload.audioTypes`).
pub(crate) const AUDIO_TYPES: [&str; 8] = ["mp3", "m4a", "aac", "wav", "aif", "aiff", "caf", "flac"];
/// Largest download kept (200 MiB, like the original).
pub(crate) const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Overall request timeout.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(120);
/// Longest URL accepted.
const MAX_URL_CHARS: usize = 4096;
/// Read/write block while streaming the body.
const CHUNK: usize = 64 * 1024;

/// What `download_media` asked for.
pub(crate) struct Request<'a> {
    pub url: &'a str,
    pub name: Option<&'a str>,
    pub source_page: Option<&'a str>,
    pub licence: Option<&'a str>,
    pub folder: &'a Path,
}

/// A finished, verified download.
#[derive(Debug)]
pub(crate) struct Fetched {
    /// The file in the Downloaded Music folder.
    pub path: PathBuf,
    pub bytes: u64,
    pub content_type: Option<String>,
    /// The URL after redirects.
    pub final_url: String,
}

/// Validates the URL and fetches it into `folder`. Returns the saved file;
/// the caller still verifies it is playable audio.
pub(crate) fn fetch(request: &Request<'_>) -> Result<Fetched, ToolError> {
    let url = request.url.trim();
    let (scheme, host) = split_scheme_and_host(url)?;
    let loopback = is_loopback(&host);
    match scheme.as_str() {
        "https" => {}
        "http" if loopback => {}
        _ => {
            return Err(ToolError::new(
                "Use an https link to the audio file (plain http is only accepted from this machine's own loopback address).",
            ));
        }
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(TIMEOUT)
        .redirects(5)
        .build();
    let response = match agent.get(url).set("User-Agent", "Editroom").call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, _)) => {
            return Err(ToolError::new(format!(
                "The site answered {status}; that link didn't give a file."
            )));
        }
        Err(ureq::Error::Transport(error)) => {
            return Err(ToolError::new(format!(
                "Couldn't download it: {}",
                scrub_url(&error.to_string(), url)
            )));
        }
    };
    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(ToolError::new(format!(
            "The site answered {status}; that link didn't give a file."
        )));
    }
    let content_type = response
        .header("Content-Type")
        .map(|value| value.to_ascii_lowercase());
    if let Some(mime) = &content_type
        && (mime.starts_with("text/") || mime.contains("html") || mime.contains("json"))
    {
        return Err(ToolError::new(
            "That link is a web page, not an audio file. Find the direct link to the file (it usually ends in .mp3 or .wav).",
        ));
    }
    if let Some(length) = response
        .header("Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        && length > MAX_BYTES
    {
        return Err(ToolError::new(
            "That file is over 200 MB, too big for a music track.",
        ));
    }
    let suggested = response
        .header("Content-Disposition")
        .and_then(disposition_filename);
    let final_url = response.get_url().to_owned();
    let extension = extension_for(url, suggested.as_deref(), content_type.as_deref());
    let base = clean_name(
        request
            .name
            .or(suggested
                .as_deref()
                .map(|s| s as &str)
                .map(Path::new)
                .and_then(Path::file_stem)
                .and_then(|s| s.to_str()))
            .unwrap_or_else(|| {
                Path::new(url_path(url))
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Music")
            }),
    );
    std::fs::create_dir_all(request.folder).map_err(|error| {
        ToolError::new(format!(
            "cannot create the Downloaded Music folder {}: {error}",
            request.folder.display()
        ))
    })?;
    let destination = free_name(request.folder, &base, &extension);
    let temp = destination.with_extension(format!(
        "part-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let result = stream_to_file(response.into_reader(), &temp);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(error);
    }
    let bytes = result.expect("checked above");
    if bytes == 0 {
        let _ = std::fs::remove_file(&temp);
        return Err(ToolError::new("The download was empty."));
    }
    if let Err(error) = std::fs::rename(&temp, &destination) {
        let _ = std::fs::remove_file(&temp);
        return Err(ToolError::new(format!(
            "cannot move the download to {}: {error}",
            destination.display()
        )));
    }
    Ok(Fetched {
        path: destination,
        bytes,
        content_type: content_type.map(|mime| mime.split(';').next().unwrap_or("").trim().to_owned()),
        final_url,
    })
}

/// Copies the body into `path` in chunks, refusing more than `MAX_BYTES`.
fn stream_to_file(reader: impl Read, path: &Path) -> Result<u64, ToolError> {
    let mut reader = reader;
    let mut file = std::fs::File::create(path)
        .map_err(|error| ToolError::new(format!("{}: {error}", path.display())))?;
    let mut buffer = vec![0_u8; CHUNK];
    let mut total = 0_u64;
    loop {
        let read = reader.read(&mut buffer).map_err(|error| {
            ToolError::new(format!("Couldn't download it: {error}"))
        })?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > MAX_BYTES {
            return Err(ToolError::new(
                "That file is over 200 MB, too big for a music track.",
            ));
        }
        std::io::Write::write_all(&mut file, &buffer[..read]).map_err(|error| {
            ToolError::new(format!("{}: {error}", path.display()))
        })?;
    }
    std::io::Write::flush(&mut file).map_err(|error| {
        ToolError::new(format!("{}: {error}", path.display()))
    })?;
    Ok(total)
}

/// Appends where a downloaded file came from to `Sources.txt` beside it
/// (original `MediaDownload.fetch`): file name, date, link, page, licence.
pub(crate) fn record_source(
    folder: &Path,
    file: &Path,
    url: &str,
    source_page: Option<&str>,
    licence: Option<&str>,
) -> Result<(), ToolError> {
    let note = folder.join("Sources.txt");
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let entry = format!(
        "{name}\n  Downloaded: {}\n  File: {url}\n  Found on: {}\n  Licence: {}\n\n\n",
        iso8601_now(),
        source_page.unwrap_or("not given"),
        licence.unwrap_or("not given")
    );
    let existing = match std::fs::read(&note) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            return Err(ToolError::new(format!(
                "cannot read {}: {error}",
                note.display()
            )));
        }
    };
    let mut bytes = existing;
    bytes.extend_from_slice(entry.as_bytes());
    std::fs::write(&note, bytes).map_err(|error| {
        ToolError::new(format!("cannot write {}: {error}", note.display()))
    })
}

/// `YYYY-MM-DDThh:mm:ssZ` for now (UTC), without a date crate.
fn iso8601_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let (year, month, day) = civil_from_days(days);
    let clock = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        clock / 3600,
        (clock % 3600) / 60,
        clock % 60
    )
}

/// Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Splits `scheme://host...` into the lowercased scheme and host (without
/// userinfo or port); refuses anything that is not a plain http(s) URL.
fn split_scheme_and_host(url: &str) -> Result<(String, String), ToolError> {
    if url.is_empty() || url.len() > MAX_URL_CHARS || url.chars().any(char::is_whitespace) {
        return Err(ToolError::new(
            "url is needed: the https link to the audio file.",
        ));
    }
    if url.chars().any(|c| c.is_control() || c == '\\' || c == '"' || c == '\'' || !c.is_ascii()) {
        return Err(ToolError::new(format!(
            "url has characters a link cannot have: {url}"
        )));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(ToolError::new(
            "Use an https link to the audio file.",
        ));
    };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(ToolError::new(
            "Use an https link to the audio file.",
        ));
    }
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority.as_str(),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let host = if host.starts_with('[') {
        host.to_owned()
    } else {
        host.split(':').next().unwrap_or("").to_owned()
    };
    if host.is_empty() {
        return Err(ToolError::new(
            "Use an https link to the audio file.",
        ));
    }
    Ok((scheme, host))
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "::1"
        || host == "[::1]"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn url_path(url: &str) -> &str {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let without_query = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme);
    match without_query.find('/') {
        Some(index) => &without_query[index..],
        None => "/",
    }
}

/// The file extension: from the link, the server's file name, or the MIME
/// type, in that order (original logic); `mp3` when nothing says.
fn extension_for(url: &str, suggested: Option<&str>, mime: Option<&str>) -> String {
    let from_url = Path::new(url_path(url))
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if let Some(ext) = from_url.as_deref()
        && AUDIO_TYPES.contains(&ext)
    {
        return ext.to_owned();
    }
    if let Some(name) = suggested
        && let Some(ext) = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
        && AUDIO_TYPES.contains(&ext.as_str())
    {
        return ext;
    }
    match mime.map(|m| m.split(';').next().unwrap_or("").trim()) {
        Some("audio/mpeg") | Some("audio/mp3") => "mp3",
        Some("audio/mp4") | Some("audio/x-m4a") | Some("audio/aac") => "m4a",
        Some("audio/wav") | Some("audio/x-wav") | Some("audio/wave") => "wav",
        Some("audio/aiff") | Some("audio/x-aiff") => "aiff",
        Some("audio/flac") | Some("audio/x-flac") => "flac",
        _ => "mp3",
    }
    .to_owned()
}

/// `filename=` (or RFC 5987 `filename*=`) from a Content-Disposition header.
fn disposition_filename(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    for (key, encoded) in [("filename*=", true), ("filename=", false)] {
        if let Some(index) = lower.find(key) {
            let rest = &value[index + key.len()..];
            let mut raw = rest.split(';').next().unwrap_or("").trim();
            if encoded {
                raw = raw.split('\'').nth(2).unwrap_or(raw);
            } else {
                raw = raw.trim_matches('"');
            }
            let decoded = if encoded {
                percent_decode(raw)
            } else {
                raw.to_owned()
            };
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len() + 0
            && index + 2 <= bytes.len() - 1
            && let Ok(value) = u8::from_str_radix(&text[index + 1..index + 3], 16)
        {
            out.push(value);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The name a file gets: path separators, controls and other bad characters
/// become spaces, trimmed, at most 80 characters (original `clean`).
fn clean_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '?' | '%' | '*' | '|' | '"' | '<' | '>')
                || c.is_control()
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Music".to_owned()
    } else {
        trimmed.chars().take(80).collect()
    }
}

/// `<folder>/<base>.<ext>`, or `<base> 2`, `<base> 3`… when taken.
fn free_name(folder: &Path, base: &str, extension: &str) -> PathBuf {
    let mut candidate = folder.join(base).with_extension(extension);
    let mut n = 2;
    while candidate.exists() {
        candidate = folder
            .join(format!("{base} {n}"))
            .with_extension(extension);
        n += 1;
    }
    candidate
}

/// Transport errors can echo the full URL (query included); the tool error
/// keeps the host path but drops any query so a signed link is not logged.
fn scrub_url(message: &str, url: &str) -> String {
    match url.split_once('?') {
        Some((head, query)) => message.replace(url, head).replace(query, "…"),
        None => message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_guard_accepts_https_and_loopback_http_only() {
        assert_eq!(
            split_scheme_and_host("https://example.com/a.mp3").unwrap(),
            ("https".into(), "example.com".into())
        );
        assert_eq!(
            split_scheme_and_host("http://127.0.0.1:8080/x.wav").unwrap(),
            ("http".into(), "127.0.0.1".into())
        );
        assert!(split_scheme_and_host("ftp://example.com/a").is_err());
        assert!(split_scheme_and_host("example.com/a.mp3").is_err());
        assert!(split_scheme_and_host("https://ex ample.com/a").is_err());
        assert!(is_loopback("localhost") && is_loopback("127.0.0.1") && is_loopback("::1"));
        assert!(!is_loopback("example.com"));
    }

    #[test]
    fn extension_follows_link_then_name_then_mime() {
        assert_eq!(extension_for("https://h/x.MP3", None, None), "mp3");
        assert_eq!(
            extension_for("https://h/download", Some("song.flac"), Some("audio/flac")),
            "flac"
        );
        assert_eq!(
            extension_for("https://h/download", None, Some("audio/x-m4a; charset=binary")),
            "m4a"
        );
        assert_eq!(extension_for("https://h/download", None, None), "mp3");
        assert_eq!(
            disposition_filename("attachment; filename=\"song.wav\"").as_deref(),
            Some("song.wav")
        );
        assert_eq!(
            disposition_filename("attachment; filename*=UTF-8''my%20song.mp3").as_deref(),
            Some("my song.mp3")
        );
    }

    #[test]
    fn names_are_cleaned_and_made_unique() {
        assert_eq!(clean_name("  a/b:c?d  "), "a b c d");
        assert_eq!(clean_name("///"), "Music");
        let dir = std::env::temp_dir().join(format!("editroom-mcp-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let first = free_name(&dir, "Song", "mp3");
        std::fs::write(&first, b"x").expect("write");
        let second = free_name(&dir, "Song", "mp3");
        assert!(second.to_string_lossy().ends_with("Song 2.mp3"), "{second:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn civil_dates_match_the_calendar() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(20_386), (2025, 9, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert!(iso8601_now().ends_with('Z'));
    }
}
