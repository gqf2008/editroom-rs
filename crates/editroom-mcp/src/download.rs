//! `download_media`: fetch one audio file over HTTP(S) into the project's
//! "Downloaded Music" folder, the way the original's `MCP/MediaDownload.swift`
//! does — only audio is kept, the file is verified as playable sound before
//! it is accepted, and where it came from and what its licence allows are
//! written down beside it (`Sources.txt`).
//!
//! Guards (original + additions for a headless server):
//! - `https://` only; plain `http://` is accepted for loopback hosts alone
//!   (a local relay, or the test's fake server) so nothing travels in clear.
//! - Redirects are followed manually (at most five), and **every** hop is
//!   re-validated with the same rule: an `https` link whose host is a
//!   literal loopback / private / link-local / unique-local address (or a DNS
//!   name that resolves to one) is refused, so a 302 cannot downgrade to
//!   plain HTTP or reach this machine / the local network (SSRF guard).
//!   DNS rebinding between this check and ureq's own connect is not covered;
//!   the resolved addresses are checked as they resolve here.
//! - 2xx only; a web page (`text/*`, `*html*`, `*json*`) is refused.
//! - Non-empty and at most 200 MiB, streamed to a private `.part` file and
//!   counted on the way in (an over-long body is cut off, not buffered).
//! - One overall timeout (120 s like the original's request timeout).
//! - Every failure removes the partial file; nothing is kept half-written.
//! - `Sources.txt` is refused when it is a symlink/non-file (checked with
//!   `symlink_metadata` and `O_NOFOLLOW` on Unix), and every written field is
//!   sanitised so a URL/page/licence cannot inject new lines or control
//!   characters.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use url::{Host, Url};

use crate::protocol::ToolError;

/// Audio extensions the original keeps (`MediaDownload.audioTypes`).
pub(crate) const AUDIO_TYPES: [&str; 8] =
    ["mp3", "m4a", "aac", "wav", "aif", "aiff", "caf", "flac"];
/// Largest download kept (200 MiB, like the original).
pub(crate) const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Overall request timeout.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(120);
/// Longest URL accepted.
const MAX_URL_CHARS: usize = 4096;
/// Longest field written into Sources.txt.
const MAX_FIELD_CHARS: usize = 2000;
/// Most redirect hops followed.
const MAX_REDIRECTS: usize = 5;
/// Read/write block while streaming the body.
const CHUNK: usize = 64 * 1024;

/// What `download_media` asked for.
pub(crate) struct Request<'a> {
    pub url: &'a str,
    pub name: Option<&'a str>,
    pub folder: &'a Path,
}

/// A finished, verified download.
#[derive(Debug)]
pub(crate) struct Fetched {
    /// The file in the Downloaded Music folder.
    pub path: PathBuf,
    pub bytes: u64,
    /// The URL after redirects.
    pub final_url: String,
}

/// Validates the URL and fetches it into `folder`. Returns the saved file;
/// the caller still verifies it is playable audio.
pub(crate) fn fetch(request: &Request<'_>) -> Result<Fetched, ToolError> {
    let mut current = validate_url(request.url)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(TIMEOUT)
        .redirects(0)
        .build();
    let mut redirects = 0usize;
    let response = loop {
        match agent
            .get(current.as_str())
            .set("User-Agent", "Editroom")
            .call()
        {
            Ok(response) => {
                let status = response.status();
                if (300..400).contains(&status) {
                    current = redirect_target(&current, &response, status, redirects)?;
                    redirects += 1;
                    continue;
                }
                if !(200..300).contains(&status) {
                    return Err(ToolError::new(format!(
                        "The site answered {status}; that link didn't give a file."
                    )));
                }
                break response;
            }
            Err(ureq::Error::Status(status, response)) if (300..400).contains(&status) => {
                current = redirect_target(&current, &response, status, redirects)?;
                redirects += 1;
            }
            Err(ureq::Error::Status(status, _)) => {
                return Err(ToolError::new(format!(
                    "The site answered {status}; that link didn't give a file."
                )));
            }
            Err(ureq::Error::Transport(error)) => {
                return Err(ToolError::new(format!(
                    "Couldn't download it: {}",
                    scrub_url(&error.to_string(), current.as_str())
                )));
            }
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
    let final_url = current.to_string();
    let extension = extension_for(
        current.as_str(),
        suggested.as_deref(),
        content_type.as_deref(),
    );
    let base = clean_name(
        request
            .name
            .or(suggested
                .as_deref()
                .map(Path::new)
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str()))
            .unwrap_or_else(|| {
                Path::new(url_path(current.as_str()))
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
    if destination.parent() != Some(request.folder) {
        return Err(ToolError::new(
            "the download name did not stay inside the Downloaded Music folder",
        ));
    }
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
        final_url,
    })
}

/// Reads the `Location` of a 3xx response, resolves it against `current`,
/// and applies the same URL policy before the next request is made.
fn redirect_target(
    current: &Url,
    response: &ureq::Response,
    status: u16,
    redirects: usize,
) -> Result<Url, ToolError> {
    if redirects >= MAX_REDIRECTS {
        return Err(ToolError::new(
            "Too many redirects: the link kept redirecting (more than five hops).",
        ));
    }
    let Some(location) = response.header("Location") else {
        return Err(ToolError::new(format!(
            "The site answered {status} without a redirect location."
        )));
    };
    let location = location.trim();
    if location.is_empty()
        || location
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(ToolError::new("The redirect target is not a valid link."));
    }
    let next = current
        .join(location)
        .map_err(|_| ToolError::new("The redirect target is not a valid link."))?;
    validate_parsed_url(&next)
        .map_err(|error| ToolError::new(format!("The redirect was refused: {}", error.message)))?;
    Ok(next)
}

/// Parses `raw` and applies the scheme/host policy (see the module docs).
fn validate_url(raw: &str) -> Result<Url, ToolError> {
    let text = raw.trim();
    if text.is_empty() || text.len() > MAX_URL_CHARS || text.chars().any(char::is_whitespace) {
        return Err(ToolError::new(
            "url is needed: the https link to the audio file.",
        ));
    }
    if text
        .chars()
        .any(|c| c.is_control() || c == '\\' || c == '"' || c == '\'')
    {
        return Err(ToolError::new(format!(
            "url has characters a link cannot have: {}",
            scrub_url(text, text)
        )));
    }
    let parsed =
        Url::parse(text).map_err(|_| ToolError::new("Use an https link to the audio file."))?;
    validate_parsed_url(&parsed)?;
    Ok(parsed)
}

fn loopback_error() -> ToolError {
    ToolError::new(
        "Use an https link to the audio file (plain http is only accepted from this machine's own loopback address).",
    )
}

fn blocked_remote_error() -> ToolError {
    ToolError::new(
        "That link points at a local, private or link-local address; refusing to download from it.",
    )
}

fn validate_parsed_url(url: &Url) -> Result<(), ToolError> {
    let Some(host) = url.host() else {
        return Err(ToolError::new("Use an https link to the audio file."));
    };
    match url.scheme() {
        "https" => {
            match host {
                Host::Ipv4(ip) => {
                    if is_blocked_remote(IpAddr::V4(ip)) {
                        return Err(blocked_remote_error());
                    }
                }
                Host::Ipv6(ip) => {
                    if is_blocked_remote(IpAddr::V6(ip)) {
                        return Err(blocked_remote_error());
                    }
                }
                Host::Domain(domain) => {
                    let name = domain.trim_end_matches('.').to_ascii_lowercase();
                    if name.is_empty() || name == "localhost" || name.ends_with(".localhost") {
                        return Err(blocked_remote_error());
                    }
                    let port = url.port_or_known_default().unwrap_or(443);
                    let addrs: Vec<SocketAddr> = (name.as_str(), port)
                        .to_socket_addrs()
                        .map_err(|_| ToolError::new(format!("Couldn't resolve the host {name}.")))?
                        .collect();
                    if addrs.is_empty() {
                        return Err(ToolError::new(format!("Couldn't resolve the host {name}.")));
                    }
                    if addrs.iter().any(|addr| is_blocked_remote(addr.ip())) {
                        return Err(blocked_remote_error());
                    }
                }
            }
            Ok(())
        }
        "http" => {
            let loopback = match host {
                Host::Ipv4(ip) => ip.is_loopback(),
                Host::Ipv6(ip) => ip.is_loopback(),
                Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
            };
            if loopback {
                Ok(())
            } else {
                Err(loopback_error())
            }
        }
        _ => Err(ToolError::new("Use an https link to the audio file.")),
    }
}

/// Addresses a remote download must never reach: loopback, RFC1918 private,
/// CGNAT 100.64.0.0/10, 0.0.0.0/8, link-local, documentation, multicast,
/// unspecified, broadcast, unique-local IPv6 and IPv4-mapped forms.
fn is_blocked_remote(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            v.is_loopback()
                || v.is_private()
                || is_ipv4_cgnat(v)
                || v.octets()[0] == 0
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || is_ipv4_documentation(v)
        }
        IpAddr::V6(v) => {
            if v.is_loopback() || v.is_unspecified() || v.is_multicast() {
                return true;
            }
            let segments = v.segments();
            // Unique local fc00::/7 and link-local fe80::/10.
            if (segments[0] & 0xfe00) == 0xfc00 || (segments[0] & 0xffc0) == 0xfe80 {
                return true;
            }
            // IPv4-mapped ::ffff:a.b.c.d.
            if segments[0..5] == [0, 0, 0, 0, 0] && segments[5] == 0xffff {
                let mapped = Ipv4Addr::new(
                    (segments[6] >> 8) as u8,
                    segments[6] as u8,
                    (segments[7] >> 8) as u8,
                    segments[7] as u8,
                );
                return is_blocked_remote(IpAddr::V4(mapped));
            }
            false
        }
    }
}

/// Shared address space 100.64.0.0/10 (RFC 6598, carrier-grade NAT).
fn is_ipv4_cgnat(v: Ipv4Addr) -> bool {
    let octets = v.octets();
    octets[0] == 100 && (64..=127).contains(&octets[1])
}

fn is_ipv4_documentation(v: Ipv4Addr) -> bool {
    let octets = v.octets();
    (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
        || (octets[0] == 198 && octets[1] == 51 && octets[2] == 100)
        || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
}

/// Copies the body into `path` in chunks, refusing more than `MAX_BYTES`.
fn stream_to_file(reader: impl Read, path: &Path) -> Result<u64, ToolError> {
    let mut reader = reader;
    let mut file = std::fs::File::create(path)
        .map_err(|error| ToolError::new(format!("{}: {error}", path.display())))?;
    let mut buffer = vec![0_u8; CHUNK];
    let mut total = 0_u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| ToolError::new(format!("Couldn't download it: {error}")))?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > MAX_BYTES {
            return Err(ToolError::new(
                "That file is over 200 MB, too big for a music track.",
            ));
        }
        file.write_all(&buffer[..read])
            .map_err(|error| ToolError::new(format!("{}: {error}", path.display())))?;
    }
    file.flush()
        .map_err(|error| ToolError::new(format!("{}: {error}", path.display())))?;
    Ok(total)
}

/// One line of Sources.txt: controls/newlines become spaces, trimmed, capped.
fn sanitize_field(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    trimmed.chars().take(MAX_FIELD_CHARS).collect()
}

/// Appends where a downloaded file came from to `Sources.txt` beside it
/// (original `MediaDownload.fetch`): file name, date, link, page, licence.
/// Refuses a symlinked/non-regular Sources.txt and sanitises every field.
pub(crate) fn record_source(
    folder: &Path,
    file: &Path,
    url: &str,
    source_page: Option<&str>,
    licence: Option<&str>,
) -> Result<(), ToolError> {
    let note = folder.join("Sources.txt");
    match std::fs::symlink_metadata(&note) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(ToolError::new(format!(
                    "{} is not a plain file; refusing to write the download source beside the music",
                    note.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(ToolError::new(format!(
                "cannot inspect {}: {error}",
                note.display()
            )));
        }
    }
    let name = sanitize_field(
        &file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let entry = format!(
        "{name}\n  Downloaded: {}\n  File: {}\n  Found on: {}\n  Licence: {}\n\n\n",
        iso8601_now(),
        sanitize_field(url),
        sanitize_field(source_page.unwrap_or("not given")),
        sanitize_field(licence.unwrap_or("not given"))
    );
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut handle = options.open(&note).map_err(|error| {
        ToolError::new(format!(
            "cannot open {} for the download source: {error}",
            note.display()
        ))
    })?;
    handle
        .write_all(entry.as_bytes())
        .map_err(|error| ToolError::new(format!("cannot write {}: {error}", note.display())))?;
    handle
        .flush()
        .map_err(|error| ToolError::new(format!("cannot write {}: {error}", note.display())))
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
            && index + 2 < bytes.len()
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
            if matches!(
                c,
                '/' | '\\' | ':' | '?' | '%' | '*' | '|' | '"' | '<' | '>'
            ) || c.is_control()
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
    while candidate.exists() || std::fs::symlink_metadata(&candidate).is_ok() {
        candidate = folder.join(format!("{base} {n}")).with_extension(extension);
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
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "editroom-mcp-dl-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn spawn_server(handler: impl Fn(&str) -> String + Send + 'static) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let port = listener.local_addr().expect("local addr").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    break;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                let mut buffer = [0_u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let response = handler(&path);
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (port, hits)
    }

    #[test]
    fn url_guard_accepts_public_https_and_loopback_http() {
        let parsed = validate_url("https://93.184.216.34/a.mp3").expect("public https");
        assert_eq!(parsed.scheme(), "https");
        assert_eq!(parsed.host_str(), Some("93.184.216.34"));
        let parsed = validate_url("http://127.0.0.1:8080/x.wav").expect("loopback v4");
        assert_eq!(parsed.scheme(), "http");
        let parsed = validate_url("http://localhost:8080/x.wav").expect("localhost");
        assert_eq!(parsed.host_str(), Some("localhost"));
        let parsed = validate_url("http://[::1]:8080/x.wav").expect("loopback v6");
        assert_eq!(parsed.host_str(), Some("[::1]"));
        assert!(validate_url("ftp://93.184.216.34/a").is_err());
        assert!(validate_url("example.com/a.mp3").is_err());
        assert!(validate_url("https://93.184.216.34/ex ample.mp3").is_err());
        assert!(validate_url("http://93.184.216.34/x.wav").is_err());
        assert!(validate_url("http://[::1]:8080/x.wav").is_ok());
        assert!(validate_url("http://[fe80::1]/x.wav").is_err());
    }

    #[test]
    fn https_to_local_private_and_link_local_addresses_is_refused() {
        for url in [
            "https://127.0.0.1/a.mp3",
            "https://10.0.0.1/a.mp3",
            "https://172.16.5.4/a.mp3",
            "https://192.168.1.1/a.mp3",
            "https://100.64.0.1/a.mp3",
            "https://100.127.255.1/a.mp3",
            "https://0.1.2.3/a.mp3",
            "https://169.254.1.1/a.mp3",
            "https://0.0.0.0/a.mp3",
            "https://[::1]/a.mp3",
            "https://[fe80::1]/a.mp3",
            "https://[fd00::1]/a.mp3",
            "https://[::ffff:192.168.1.1]/a.mp3",
            "https://localhost/a.mp3",
        ] {
            let error = validate_url(url).expect_err(url);
            assert!(
                error.message.contains("local, private or link-local")
                    || error.message.contains("https link"),
                "{url}: {}",
                error.message
            );
        }
        for blocked in [
            "100.64.0.0",
            "100.64.0.1",
            "100.127.255.255",
            "0.0.0.0",
            "0.1.2.3",
            "0.255.255.255",
        ] {
            let ip: IpAddr = blocked.parse().expect("ip");
            assert!(is_blocked_remote(ip), "{blocked} must be blocked");
        }
        for allowed in ["100.63.255.255", "100.128.0.0", "1.1.1.1", "8.8.8.8"] {
            let ip: IpAddr = allowed.parse().expect("ip");
            assert!(!is_blocked_remote(ip), "{allowed} must be allowed");
        }
    }

    #[test]
    fn a_redirect_to_plain_http_outside_loopback_is_refused_without_connecting() {
        let (port, hits) = spawn_server(|_| {
            "HTTP/1.1 302 Found\r\nLocation: http://192.0.2.1/a.wav\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_owned()
        });
        let dir = scratch("redirect-http");
        let error = fetch(&Request {
            url: &format!("http://127.0.0.1:{port}/redir.wav"),
            name: None,
            folder: &dir,
        })
        .expect_err("redirect to remote plain http must fail");
        assert!(
            error.message.contains("redirect was refused") && error.message.contains("loopback"),
            "{}",
            error.message
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "only the loopback hop is requested"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_redirect_to_a_private_https_address_is_refused() {
        let (port, hits) = spawn_server(|_| {
            "HTTP/1.1 302 Found\r\nLocation: https://192.168.1.1/a.wav\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_owned()
        });
        let dir = scratch("redirect-private");
        let error = fetch(&Request {
            url: &format!("http://127.0.0.1:{port}/redir.wav"),
            name: None,
            folder: &dir,
        })
        .expect_err("redirect to private https must fail");
        assert!(
            error.message.contains("local, private or link-local"),
            "{}",
            error.message
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redirect_loops_stop_after_five_hops() {
        let (port, hits) = spawn_server(|_| {
            "HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_owned()
        });
        let dir = scratch("redirect-loop");
        let error = fetch(&Request {
            url: &format!("http://127.0.0.1:{port}/loop"),
            name: None,
            folder: &dir,
        })
        .expect_err("redirect loop must fail");
        assert!(
            error.message.contains("Too many redirects"),
            "{}",
            error.message
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            6,
            "initial request + five redirects"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_declared_body_over_the_size_cap_is_refused() {
        let (port, _) = spawn_server(|_| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MAX_BYTES + 1
            )
        });
        let dir = scratch("size-cap");
        let error = fetch(&Request {
            url: &format!("http://127.0.0.1:{port}/big.wav"),
            name: None,
            folder: &dir,
        })
        .expect_err("oversized body must fail");
        assert!(error.message.contains("over 200 MB"), "{}", error.message);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extension_follows_link_then_name_then_mime() {
        assert_eq!(extension_for("https://h/x.MP3", None, None), "mp3");
        assert_eq!(
            extension_for("https://h/download", Some("song.flac"), Some("audio/flac")),
            "flac"
        );
        assert_eq!(
            extension_for(
                "https://h/download",
                None,
                Some("audio/x-m4a; charset=binary")
            ),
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
        assert_eq!(clean_name("a\nb\tc"), "a b c");
        let dir = scratch("names");
        let first = free_name(&dir, "Song", "mp3");
        std::fs::write(&first, b"x").expect("write");
        let second = free_name(&dir, "Song", "mp3");
        assert!(
            second.to_string_lossy().ends_with("Song 2.mp3"),
            "{second:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sources_txt_sanitizes_control_characters() {
        let dir = scratch("sources-sanitize");
        let folder = dir.join("Downloaded Music");
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("song.wav");
        std::fs::write(&file, b"x").expect("file");
        record_source(
            &folder,
            &file,
            "https://example.com/a.mp3?x=1\nLicence: evil",
            Some("page\r\nFound on: bad"),
            Some("CC0\x07"),
        )
        .expect("record");
        let text = std::fs::read_to_string(folder.join("Sources.txt")).expect("read");
        assert!(text.contains("Licence: CC0"), "{text}");
        assert!(!text.contains("\nFound on: bad"), "{text}");
        assert!(!text.contains("\nLicence: evil"), "{text}");
        assert_eq!(sanitize_field("a\r\nb\tc"), "a  b c");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn sources_txt_refuses_a_symlink() {
        let dir = scratch("sources-symlink");
        let folder = dir.join("Downloaded Music");
        std::fs::create_dir_all(&folder).expect("folder");
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, b"untouched").expect("outside");
        std::os::unix::fs::symlink(&outside, folder.join("Sources.txt")).expect("symlink");
        let file = folder.join("song.wav");
        std::fs::write(&file, b"x").expect("file");
        let error = record_source(&folder, &file, "https://example.com/a.mp3", None, None)
            .expect_err("symlinked Sources.txt must be refused");
        assert!(error.message.contains("plain file"), "{}", error.message);
        assert_eq!(std::fs::read(&outside).expect("read"), b"untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn civil_dates_match_the_calendar() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(20_332), (2025, 9, 1));
        assert_eq!(civil_from_days(20_386), (2025, 10, 25));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert!(iso8601_now().ends_with('Z'));
    }
}
