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
//!   DNS rebinding between this check and the connect is closed: the
//!   addresses that pass the check are the ones the socket is opened to.
//!   Each hop gets its own ureq agent whose resolver answers with exactly
//!   that address list (and refuses every other name), so a name that
//!   resolves differently by the time ureq connects is never consulted
//!   again. TLS still verifies the URL's host name (SNI and certificate)
//!   and the `Host` header is the URL's host; only the TCP peer is pinned.
//! - 2xx only; a web page (`text/*`, `*html*`, `*json*`) is refused.
//! - Non-empty and at most 200 MiB, streamed to a private `.part` file and
//!   counted on the way in (an over-long body is cut off, not buffered).
//! - One overall timeout (120 s like the original's request timeout).
//! - Every failure removes the partial file; nothing is kept half-written.
//! - `Sources.txt` is refused when it is a symlink/non-file. The check is
//!   made on the file that is actually opened, not only on the name
//!   beforehand: Unix opens with `O_NOFOLLOW`, Windows opens the reparse
//!   point itself (`FILE_FLAG_OPEN_REPARSE_POINT`) and checks the handle,
//!   so a link swapped in after the precheck is refused instead of
//!   followed. Every written field is sanitised so a URL/page/licence
//!   cannot inject new lines or control characters.

use std::fs::File;
use std::io::{self, Read, Write};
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
    fetch_with(request, &system_lookup)
}

/// How a host name becomes socket addresses: the system resolver in
/// production; the tests pass one whose answers change between lookups to
/// show the connection is pinned to what was validated.
type Lookup = dyn Fn(&str, u16) -> io::Result<Vec<SocketAddr>>;

fn system_lookup(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
    (host, port).to_socket_addrs().map(|addrs| addrs.collect())
}

/// A URL that passed the policy together with the socket addresses a
/// connection to it may be opened to: what the validation step resolved
/// and checked, resolved once per hop.
#[derive(Debug)]
struct Target {
    url: Url,
    addrs: Vec<SocketAddr>,
}

impl Target {
    fn validate(raw: &str, lookup: &Lookup) -> Result<Target, ToolError> {
        let url = validate_url_text(raw)?;
        let addrs = validate_parsed_url(&url, lookup)?;
        Ok(Target { url, addrs })
    }
}

fn fetch_with(request: &Request<'_>, lookup: &Lookup) -> Result<Fetched, ToolError> {
    let mut current = Target::validate(request.url, lookup)?;
    let mut redirects = 0usize;
    let response = loop {
        // A fresh agent per hop: its resolver only knows this hop's
        // validated addresses, and no pooled connection from an earlier
        // hop can skip the resolution.
        let agent = pinned_agent(&current.url, &current.addrs);
        match agent
            .get(current.url.as_str())
            .set("User-Agent", "Editroom")
            .call()
        {
            Ok(response) => {
                let status = response.status();
                if (300..400).contains(&status) {
                    current = redirect_target(&current.url, &response, status, redirects, lookup)?;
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
                current = redirect_target(&current.url, &response, status, redirects, lookup)?;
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
                    scrub_url(&error.to_string(), current.url.as_str())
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
    let final_url = current.url.to_string();
    let extension = extension_for(
        current.url.as_str(),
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
                Path::new(url_path(current.url.as_str()))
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
    lookup: &Lookup,
) -> Result<Target, ToolError> {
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
    let addrs = validate_parsed_url(&next, lookup)
        .map_err(|error| ToolError::new(format!("The redirect was refused: {}", error.message)))?;
    Ok(Target { url: next, addrs })
}

/// Parses `raw` and applies the textual checks: length, characters a link
/// cannot have, a parseable URL with a scheme.
fn validate_url_text(raw: &str) -> Result<Url, ToolError> {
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
    Url::parse(text).map_err(|_| ToolError::new("Use an https link to the audio file."))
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

fn validate_parsed_url(url: &Url, lookup: &Lookup) -> Result<Vec<SocketAddr>, ToolError> {
    let Some(host) = url.host() else {
        return Err(ToolError::new("Use an https link to the audio file."));
    };
    let port = url.port_or_known_default().unwrap_or(443);
    match url.scheme() {
        "https" => match host {
            Host::Ipv4(ip) => {
                if is_blocked_remote(IpAddr::V4(ip)) {
                    return Err(blocked_remote_error());
                }
                Ok(vec![SocketAddr::new(IpAddr::V4(ip), port)])
            }
            Host::Ipv6(ip) => {
                if is_blocked_remote(IpAddr::V6(ip)) {
                    return Err(blocked_remote_error());
                }
                Ok(vec![SocketAddr::new(IpAddr::V6(ip), port)])
            }
            Host::Domain(domain) => {
                let name = domain.trim_end_matches('.').to_ascii_lowercase();
                if name.is_empty() || name == "localhost" || name.ends_with(".localhost") {
                    return Err(blocked_remote_error());
                }
                let addrs = lookup(&name, port)
                    .map_err(|_| ToolError::new(format!("Couldn't resolve the host {name}.")))?;
                if addrs.is_empty() {
                    return Err(ToolError::new(format!("Couldn't resolve the host {name}.")));
                }
                if addrs.iter().any(|addr| is_blocked_remote(addr.ip())) {
                    return Err(blocked_remote_error());
                }
                Ok(addrs)
            }
        },
        "http" => {
            let loopback = match host {
                Host::Ipv4(ip) => ip.is_loopback(),
                Host::Ipv6(ip) => ip.is_loopback(),
                Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
            };
            if !loopback {
                return Err(loopback_error());
            }
            // "This machine's own address" is decided by the same lookup the
            // connection is pinned to: every address the name resolves to
            // must be loopback, or plain HTTP is not allowed to go there.
            let addrs = match host {
                Host::Ipv4(ip) => vec![SocketAddr::new(IpAddr::V4(ip), port)],
                Host::Ipv6(ip) => vec![SocketAddr::new(IpAddr::V6(ip), port)],
                Host::Domain(domain) => {
                    let name = domain.trim_end_matches('.').to_ascii_lowercase();
                    lookup(&name, port)
                        .map_err(|_| ToolError::new(format!("Couldn't resolve the host {name}.")))?
                }
            };
            if addrs.is_empty() || addrs.iter().any(|addr| !addr.ip().is_loopback()) {
                return Err(loopback_error());
            }
            Ok(addrs)
        }
        _ => Err(ToolError::new("Use an https link to the audio file.")),
    }
}

/// An agent whose resolver knows exactly the `addrs` validated for `url`
/// and nothing else: ureq asks it for the URL's own `host:port` when it
/// opens the socket, gets the pinned list, and any other name (a proxy, if
/// one were ever configured) is refused rather than resolved. TLS SNI,
/// certificate verification and the `Host` header come from the URL, not
/// from these addresses.
fn pinned_agent(url: &Url, addrs: &[SocketAddr]) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(TIMEOUT)
        .redirects(0)
        .resolver(pinned_resolver(url, addrs))
        .build()
}

fn pinned_resolver(url: &Url, addrs: &[SocketAddr]) -> impl ureq::Resolver + 'static {
    let netloc = netloc_of(url);
    let pinned = addrs.to_vec();
    move |asked: &str| {
        if asked != netloc {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to resolve a host that was not validated",
            ));
        }
        Ok(pinned.clone())
    }
}

/// `host:port` the way ureq's `connect_host` asks its resolver: the URL's
/// `host_str()` (brackets included for IPv6) and the explicit or
/// scheme-default port.
fn netloc_of(url: &Url) -> String {
    let port = url.port().unwrap_or(match url.scheme() {
        "https" => 443,
        _ => 80,
    });
    format!("{}:{}", url.host_str().unwrap_or_default(), port)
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
                    "{} {NOT_A_PLAIN_FILE}",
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
    let mut handle = open_sources_note(&note)?;
    handle
        .write_all(entry.as_bytes())
        .map_err(|error| ToolError::new(format!("cannot write {}: {error}", note.display())))?;
    handle
        .flush()
        .map_err(|error| ToolError::new(format!("cannot write {}: {error}", note.display())))
}

const NOT_A_PLAIN_FILE: &str =
    "is not a plain file; refusing to write the download source beside the music";

/// Opens `Sources.txt` for appending without ever writing through a link,
/// whichever way the name changed since `symlink_metadata` saw it. Unix
/// opens with `O_NOFOLLOW`: a symlink in the last component fails with
/// ELOOP. Windows has no such flag for `CreateFile`; it opens the reparse
/// point itself (`FILE_FLAG_OPEN_REPARSE_POINT`) and the check below is
/// made on the handle that will be written to, so a symlink or junction
/// swapped in after the precheck is seen and refused, not followed (a
/// handle's reparse-point attribute is what `is_symlink` reports there).
/// The same check refuses a FIFO or device in place of the file on every
/// platform; `O_NONBLOCK` keeps such an open from waiting for a reader.
fn open_sources_note(note: &Path) -> Result<File, ToolError> {
    let not_plain = || ToolError::new(format!("{} {NOT_A_PLAIN_FILE}", note.display()));
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: open the reparse point itself, not
        // its target. Read access is only there so the handle carries the
        // attribute rights the metadata check needs.
        options.read(true).custom_flags(0x0020_0000);
    }
    let handle = options.open(note).map_err(|error| {
        ToolError::new(format!(
            "cannot open {} for the download source: {error}",
            note.display()
        ))
    })?;
    match handle.metadata() {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => Ok(handle),
        Ok(_) => Err(not_plain()),
        Err(error) => Err(ToolError::new(format!(
            "cannot inspect the opened {}: {error}",
            note.display()
        ))),
    }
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

    /// The policy check with the system resolver, URL only (what the
    /// accept/refuse tests look at).
    fn validate_url(raw: &str) -> Result<Url, ToolError> {
        Target::validate(raw, &system_lookup).map(|target| target.url)
    }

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

    /// A loopback server answering `handler(path)` on IPv4, or on IPv6
    /// when `v6` (skips when the machine has no IPv6 loopback).
    fn spawn_server_on(
        v6: bool,
        handler: impl Fn(&str) -> String + Send + 'static,
    ) -> Option<(u16, Arc<AtomicUsize>)> {
        let bind = if v6 { "[::1]:0" } else { "127.0.0.1:0" };
        let listener = TcpListener::bind(bind).ok()?;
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
        Some((port, hits))
    }

    fn spawn_server(handler: impl Fn(&str) -> String + Send + 'static) -> (u16, Arc<AtomicUsize>) {
        spawn_server_on(false, handler).expect("bind IPv4 test server")
    }

    /// A minimal 200 response with a four-byte body, as the loopback test
    /// servers answer.
    fn wav_response() -> String {
        "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: 4\r\nConnection: close\r\n\r\nWAVX"
            .to_owned()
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

    /// DNS rebinding: the lookup that validated the URL answered with the
    /// test server; a later lookup would answer with a private address.
    /// The connection must use the validated address (here: the server's
    /// port, not the URL's) and the name must never be looked up again —
    /// a second lookup or a system lookup would both miss the server.
    #[test]
    fn the_connection_is_pinned_to_the_validated_addresses_even_if_the_answers_change() {
        let (server_port, hits) = spawn_server(|_| wav_response());
        let lookups = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&lookups);
        let lookup = move |host: &str, port: u16| -> io::Result<Vec<SocketAddr>> {
            assert_eq!((host, port), ("localhost", 1), "the URL's own name");
            let first = counted.fetch_add(1, Ordering::SeqCst) == 0;
            match first {
                true => Ok(vec![SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    server_port,
                )]),
                false => Ok(vec![SocketAddr::new(
                    IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
                    server_port,
                )]),
            }
        };
        let dir = scratch("pinned");
        let fetched = fetch_with(
            &Request {
                url: "http://localhost:1/pinned.wav",
                name: Some("Pinned"),
                folder: &dir,
            },
            &lookup,
        )
        .expect("download through the pinned address");
        assert_eq!(std::fs::read(&fetched.path).expect("saved"), b"WAVX");
        assert_eq!(
            lookups.load(Ordering::SeqCst),
            1,
            "resolved once, at validation"
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "one connection, to the validated address"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plain-http `localhost` whose lookup leaves loopback is refused
    /// before any connection, exactly like a literal non-loopback address.
    #[test]
    fn http_localhost_whose_lookups_leave_loopback_is_refused() {
        let lookups = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&lookups);
        let lookup = move |_: &str, port: u16| -> io::Result<Vec<SocketAddr>> {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(vec![
                SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
                SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)), port),
            ])
        };
        let error =
            Target::validate("http://localhost:8080/x.wav", &lookup).expect_err("not loopback");
        assert!(error.message.contains("loopback"), "{}", error.message);
        assert_eq!(lookups.load(Ordering::SeqCst), 1);
    }

    /// The pinned resolver answers only for the URL's own `host:port`, in
    /// the form ureq asks for (`host_str`, brackets kept for IPv6, explicit
    /// or scheme-default port), and gives back the validated list.
    #[test]
    fn pinned_resolver_answers_only_the_validated_host() {
        use ureq::Resolver;
        let public = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
        let resolver =
            pinned_resolver(&Url::parse("https://example.com/a.mp3").unwrap(), &[public]);
        assert_eq!(resolver.resolve("example.com:443").unwrap(), vec![public]);
        assert!(resolver.resolve("example.com").is_err(), "no port");
        assert!(resolver.resolve("example.com:8443").is_err(), "other port");
        assert!(resolver.resolve("other.example:443").is_err(), "other host");
        assert!(
            resolver.resolve("93.184.216.34:443").is_err(),
            "not the address either"
        );
        let v6 = SocketAddr::new(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST), 8080);
        let resolver = pinned_resolver(&Url::parse("http://[::1]:8080/x.wav").unwrap(), &[v6]);
        assert_eq!(resolver.resolve("[::1]:8080").unwrap(), vec![v6]);
        let https = Url::parse("https://example.com:8443/a.mp3").unwrap();
        assert_eq!(netloc_of(&https), "example.com:8443");
        assert_eq!(
            netloc_of(&Url::parse("http://example.com/a").unwrap()),
            "example.com:80"
        );
        assert_eq!(
            netloc_of(&Url::parse("https://[2606:2800:220:1:248:1893:25c8:1946]/a").unwrap()),
            "[2606:2800:220:1:248:1893:25c8:1946]:443"
        );
    }

    /// An IPv6 literal loopback URL connects through the pinned resolver:
    /// the netloc ureq asks for keeps the brackets.
    #[test]
    fn an_ipv6_literal_loopback_url_connects_through_the_pinned_resolver() {
        let Some((port, hits)) = spawn_server_on(true, |_| wav_response()) else {
            eprintln!("skipping: no IPv6 loopback on this machine");
            return;
        };
        let dir = scratch("pinned-v6");
        let fetched = fetch(&Request {
            url: &format!("http://[::1]:{port}/v6.wav"),
            name: Some("V6"),
            folder: &dir,
        })
        .expect("IPv6 loopback download");
        assert_eq!(std::fs::read(&fetched.path).expect("saved"), b"WAVX");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A redirect to another loopback path is followed with a fresh pinned
    /// agent for the new hop.
    #[test]
    fn a_redirect_within_loopback_is_followed_through_a_pinned_agent() {
        let (port, hits) = spawn_server(|path| {
            if path == "/start.wav" {
                "HTTP/1.1 302 Found\r\nLocation: /final.wav\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_owned()
            } else {
                wav_response()
            }
        });
        let dir = scratch("redirect-ok");
        let fetched = fetch(&Request {
            url: &format!("http://127.0.0.1:{port}/start.wav"),
            name: None,
            folder: &dir,
        })
        .expect("followed");
        assert_eq!(
            fetched.final_url,
            format!("http://127.0.0.1:{port}/final.wav")
        );
        assert!(fetched.path.ends_with("final.wav"), "{:?}", fetched.path);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The open that appends to Sources.txt goes to the file it checked:
    /// a regular file is appended to (never truncated).
    #[test]
    fn opening_sources_txt_appends_to_a_plain_file() {
        let dir = scratch("sources-append");
        let note = dir.join("Sources.txt");
        open_sources_note(&note)
            .expect("created")
            .write_all(b"first\n")
            .expect("write");
        open_sources_note(&note)
            .expect("opened again")
            .write_all(b"second\n")
            .expect("append");
        assert_eq!(
            std::fs::read_to_string(&note).expect("read"),
            "first\nsecond\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_sources_txt_refuses_a_directory() {
        let dir = scratch("sources-dir");
        let note = dir.join("Sources.txt");
        std::fs::create_dir(&note).expect("dir");
        let error = open_sources_note(&note).expect_err("a directory is not a plain file");
        // The open itself fails (EISDIR) before the handle check can speak.
        assert!(
            error.message.contains("plain file") || error.message.contains("cannot open"),
            "{}",
            error.message
        );
        let error = record_source(
            &dir,
            &dir.join("song.wav"),
            "https://example.com/a.mp3",
            None,
            None,
        )
        .expect_err("record_source refuses it too");
        assert!(error.message.contains("plain file"), "{}", error.message);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The TOCTOU window: `symlink_metadata` saw a regular file, the name
    /// became a symlink before the open. The open must refuse it and the
    /// link's target must stay untouched.
    #[cfg(unix)]
    #[test]
    fn opening_sources_txt_refuses_a_link_swapped_in_after_the_precheck() {
        let dir = scratch("sources-swapped");
        let note = dir.join("Sources.txt");
        std::fs::write(&note, b"preexisting\n").expect("plain file first");
        std::fs::remove_file(&note).expect("removed");
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, b"untouched").expect("outside");
        std::os::unix::fs::symlink(&outside, &note).expect("swapped for a link");
        let error = open_sources_note(&note).expect_err("a link is refused at open time");
        assert!(error.message.contains("cannot open"), "{}", error.message);
        assert_eq!(std::fs::read(&outside).expect("read"), b"untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A FIFO in place of the file is refused without blocking on a reader.
    #[cfg(unix)]
    #[test]
    fn opening_sources_txt_refuses_a_fifo_without_blocking() {
        let dir = scratch("sources-fifo");
        let note = dir.join("Sources.txt");
        // `mkfifo(1)`: this crate forbids unsafe code, so no libc call here.
        let made = std::process::Command::new("mkfifo")
            .arg(&note)
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            eprintln!("skipping: mkfifo is not available on this machine");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let error = open_sources_note(&note).expect_err("a FIFO is not a plain file");
        assert!(
            error.message.contains("plain file") || error.message.contains("cannot open"),
            "{}",
            error.message
        );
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
